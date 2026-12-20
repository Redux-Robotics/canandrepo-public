use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, State, WebSocketUpgrade};
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use tokio::sync::watch;
use tower_http::cors::{Any, CorsLayer};

use crate::bus_state::BusState;
use crate::fw_store::FwStore;
use crate::handlers::{buses, firmware, ota, sessions};
use crate::log::*;
use crate::ota::{OtaAddress, OtaTask};
use fifocore::FIFOCore;

// -----------------------

const fn banner() -> &'static str {
    const_format::formatcp!(
        r#"<html lang="en">
<head>
<meta charset="UTF-8">
</head>
<body>
<pre>
    ____           __              ____        __          __  _          
   / __ \___  ____/ /_  ___  __   / __ \____  / /_  ____  / /_(_)_________
  / /_/ / _ \/ __  / / / / |/_/  / /_/ / __ \/ __ \/ __ \/ __/ / ___/ ___/
 / _, _/  __/ /_/ / /_/ />  <   / _, _/ /_/ / /_/ / /_/ / /_/ / /__(__  ) 
/_/ |_|\___/\__,_/\__,_/_/|_|  /_/ |_|\____/_.___/\____/\__/_/\___/____/  
</pre>

<p>ReduxCANLink is running with canandmiddlware.</p>
<p>ReduxFIFO version: {}</p>
</body>
</html>"#,
        env!("CARGO_PKG_VERSION")
    )
}

// Application state
#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) fifocore: Arc<FIFOCore>,
    pub(crate) fw_store: Arc<FwStore>,
    pub(crate) ota_clients: Arc<Mutex<FxHashMap<OtaAddress, OtaTask>>>,
    pub(crate) bus_sessions: Arc<Mutex<FxHashMap<u16, BusState>>>,
}

const CONFIGURATOR_JS: &str = include_str!("wasm/configurator.js");
const CONFIGURATOR_WASM: &[u8] = include_bytes!("wasm/configurator_bg.wasm");

// These are in order of their `.route` definitions

/// `/version`
async fn version_handler() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
/// `/`
async fn banner_handler() -> Html<&'static str> {
    Html(banner())
}

/// `/configurator`
async fn configurator_handler() -> Html<&'static str> {
    Html(include_str!("html/configurator.html"))
}

/// `/configurator.js`
async fn configurator_js_handler() -> impl IntoResponse {
    (
        [("content-type", "text/javascript; charset=utf-8")],
        CONFIGURATOR_JS,
    )
}

/// `/configurator_bg.wasm`
async fn configurator_wasm_handler() -> impl IntoResponse {
    ([("content-type", "application/wasm")], CONFIGURATOR_WASM)
}

/// `/ws/{bus}`
async fn websocket_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(bus_id): Path<u16>,
) -> axum::response::Response {
    let fifocore = state.fifocore;
    ws.on_upgrade(move |socket| crate::websocket::handle_socket(socket, fifocore, bus_id))
}

// Generic OPTIONS handler for CORS preflight
//async fn options_handler() -> impl axum::response::IntoResponse {
//    (StatusCode::OK, "")
//}

/// Binds a fresh TCP listener to REDUXFIFO_BIND_ADDRESS or 0.0.0.0:7244
pub async fn run_web_server_with_address(
    address: impl tokio::net::ToSocketAddrs,
    fifocore: Arc<FIFOCore>,
    shutdown_pipe: watch::Receiver<bool>,
) {
    run_web_server(
        tokio::net::TcpListener::bind(address)
            .await
            .expect("Failed to bind ReduxFIFO server address"),
        fifocore,
        shutdown_pipe,
    )
    .await
}

pub(crate) fn build_router(state: AppState) -> Router {
    // CORS configuration
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_headers([
            "User-Agent".parse().unwrap(),
            "Sec-Fetch-Mode".parse().unwrap(),
            "Referer".parse().unwrap(),
            "Origin".parse().unwrap(),
            "X-Arbitration".parse().unwrap(),
            "Access-Control-Request-Method".parse().unwrap(),
            "Access-Control-Request-Headers".parse().unwrap(),
            "Content-Type".parse().unwrap(),
            "Sec-Fetch-Site".parse().unwrap(),
            "Sec-Fetch-Dest".parse().unwrap(),
            "Accept".parse().unwrap(),
        ])
        .allow_methods([
            axum::http::Method::GET,
            axum::http::Method::POST,
            axum::http::Method::OPTIONS,
        ]);

    let has_firmware_dir = state.fw_store.path().is_some();

    let mut app = Router::new()
        .route("/version", get(version_handler))
        .route("/banner", get(banner_handler))
        .route("/", get(configurator_handler))
        .route("/configurator.js", get(configurator_js_handler))
        .route("/configurator_bg.wasm", get(configurator_wasm_handler))
        .route("/ws/{bus}", axum::routing::any(websocket_handler))
        .route("/buses", get(buses::list))
        .route("/buses/open", get(buses::open))
        .route("/buses/available", get(buses::available))
        // Open a bus for session monitoring. You need to explicitly open one to do anything else.
        .route("/sessions/open/{bus}", get(sessions::open_bus))
        // Close a session monitoring session
        .route("/sessions/close/{bus}", get(sessions::close_bus))
        // Send an enumerate packet (which forces _most_ devices to enumerate their serials, except really old Canandmags)
        .route("/sessions/{bus}/enumerate", get(sessions::enumerate_bus))
        // List detected devices
        .route("/sessions/{bus}/devices/list", get(sessions::devices::list))
        // Clear the currently detected devices list
        .route(
            "/sessions/{bus}/devices/clear",
            get(sessions::devices::clear),
        )
        .route(
            "/sessions/{bus}/devices/{device_id}/arbitrate",
            get(sessions::devices::arbitrate),
        )
        .route(
            "/sessions/{bus}/devices/{device_id}/blink",
            get(sessions::devices::blink),
        )
        .route(
            "/sessions/{bus}/devices/{device_id}/set_id",
            get(sessions::devices::set_id),
        )
        .route(
            "/sessions/{bus}/devices/{device_id}/fetch_setting",
            get(sessions::devices::fetch_setting),
        )
        .route(
            "/sessions/{bus}/devices/{device_id}/set_name",
            get(sessions::devices::set_name),
        )
        .route(
            "/sessions/{bus}/devices/{device_id}/reboot",
            get(sessions::devices::reboot),
        )
        /*
        /sessions/{bus}/devices/{device_id}
         */
        .route("/ota/{bus}/{id}/start", post(ota::ota_start_handler))
        .route(
            "/ota/{bus}/{id}/start_with",
            get(ota::ota_start_with_file_handler),
        )
        .route("/ota/{bus}/{id}/status", get(ota::ota_status_handler))
        .route("/ota/{bus}/{id}/abort", get(ota::ota_abort_handler))
        .route("/firmware/schema.json", get(firmware::schema_handler));

    if has_firmware_dir {
        app = app.route("/firmware/{*path}", get(firmware::file_handler));
    }

    app.with_state(state).layer(cors)
}

/// Serves the CANLink API on an already-bound listener.
///
/// This is the socket-activation entry point: the caller owns the listener and is
/// responsible for having put it into non-blocking mode.
pub async fn run_web_server(
    listener: tokio::net::TcpListener,
    fifocore: Arc<FIFOCore>,
    mut shutdown_pipe: watch::Receiver<bool>,
) {
    let fw_store = Arc::new(FwStore::from_fs());

    let state = AppState {
        fifocore,
        fw_store,
        ota_clients: Default::default(),
        bus_sessions: Default::default(),
    };

    let app = build_router(state);

    match listener.local_addr() {
        Ok(addr) => log_info!("Starting CANLink server on {addr}"),
        Err(_) => log_info!("Starting CANLink server"),
    }

    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        shutdown_pipe.wait_for(|f| *f).await.ok();
    });

    if let Err(e) = server.await {
        log_error!("Server error: {}", e);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode, header};
    use rdxota_manifest::{FwDevice, FwEntry, FwManifest};
    use tower::ServiceExt as _;

    use super::{AppState, build_router};
    use crate::fw_store::FwStore;

    fn test_app(fw_store: FwStore) -> axum::Router {
        let fifocore = Arc::new(fifocore::FIFOCore::new(tokio::runtime::Handle::current()));
        let state = AppState {
            fifocore,
            fw_store: Arc::new(fw_store),
            ota_clients: Default::default(),
            bus_sessions: Default::default(),
        };
        build_router(state)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "canandmiddleware-fw-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn firmware_schema_and_files_served_when_dir_exists() {
        let dir = temp_dir("exists");
        let manifest = FwManifest {
            last_updated: "2026-12-15T00:00:00Z".into(),
            devices: vec![FwDevice {
                name: "canandgyro".into(),
                product_id: 2,
                min_rev_id: 0,
                max_rev_id: 1,
                tags: vec!["can".into()],
                firmwares: vec![FwEntry {
                    version: "2025.0.0".into(),
                    sha256: "deadbeef".into(),
                    path: "canandgyro/canandgyro-v2025.0.0.rdxfw".into(),
                }],
            }],
        };
        std::fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("canandgyro")).unwrap();
        std::fs::write(
            dir.join("canandgyro/canandgyro-v2025.0.0.rdxfw"),
            b"fake-firmware-bytes",
        )
        .unwrap();

        let app = test_app(FwStore::from_path(dir.clone()));

        // /firmware/schema.json is served from FwManifest even though no schema.json exists on disk.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/firmware/schema.json")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let got_manifest: FwManifest = serde_json::from_slice(&body).unwrap();
        assert_eq!(got_manifest, manifest);

        // /firmware/* serves files inside the firmware subtree.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/firmware/canandgyro/canandgyro-v2025.0.0.rdxfw")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/octet-stream"
        );
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body[..], b"fake-firmware-bytes");

        // Directory and missing files return 404.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/firmware/canandgyro")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);

        // Path traversal is rejected.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/firmware/canandgyro/../../etc/passwd")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn firmware_schema_defaults_and_files_404_when_dir_missing() {
        let missing = std::env::temp_dir().join(format!(
            "canandmiddleware-fw-test-{}-does-not-exist",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&missing);

        let app = test_app(FwStore::from_path(missing));

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/firmware/schema.json")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let got_manifest: FwManifest = serde_json::from_slice(&body).unwrap();
        assert_eq!(got_manifest, FwManifest::default());

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/firmware/canandgyro/canandgyro-v2025.0.0.rdxfw")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }
}
