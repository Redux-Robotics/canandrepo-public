use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode};
use axum::response::IntoResponse as _;
use fifocore::BusId;
use rustc_hash::FxHashMap;

use crate::handlers::DeviceIdHex;
use crate::ota::{OtaAddress, OtaTask};
use crate::rest_server::AppState;

/// ------- Web server endpoints
pub(crate) async fn ota_start_handler(
    State(state): State<AppState>,
    Path((bus, DeviceIdHex(id))): Path<(BusId, DeviceIdHex)>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let addr = OtaAddress::new(bus, id);

    if !addr.valid() {
        return (StatusCode::BAD_REQUEST, "-_-").into_response();
    }
    let mut ota_clients = state.ota_clients.lock();
    ota_clients.insert(addr, OtaTask::new(state.fifocore, addr, body.to_vec()));
    (StatusCode::OK, ":3c").into_response()
}

pub(crate) async fn ota_start_with_file_handler(
    State(state): State<AppState>,
    Path((bus, DeviceIdHex(id))): Path<(BusId, DeviceIdHex)>,
    Query(params): Query<FxHashMap<String, String>>,
) -> axum::response::Response {
    let addr = OtaAddress::new(bus, id);

    if !addr.valid() {
        return (StatusCode::BAD_REQUEST, "-_-").into_response();
    }

    let Some(firmware_path) = params.get("firmware") else {
        return (StatusCode::BAD_REQUEST, ":/").into_response();
    };

    let Some(firmware) = state.fw_store.read_firmware(firmware_path) else {
        return (StatusCode::NOT_FOUND, ";w;").into_response();
    };

    let mut ota_clients = state.ota_clients.lock();
    ota_clients.insert(addr, OtaTask::new(state.fifocore, addr, firmware));
    (StatusCode::OK, ":3c").into_response()
}


pub(crate) async fn ota_status_handler(
    State(state): State<AppState>,
    Path((bus, DeviceIdHex(id))): Path<(BusId, DeviceIdHex)>,
) -> axum::response::Response {
    let addr = OtaAddress::new(bus, id);

    let json = state
        .ota_clients
        .lock()
        .get(&addr)
        .map(|inst| inst.status_recv.borrow().clone())
        .unwrap_or_default();

    let mut response = (StatusCode::OK, axum::Json(json)).into_response();
    response
        .headers_mut()
        .insert("Content-Type", HeaderValue::from_static("application/json"));
    response
}

pub(crate) async fn ota_abort_handler(
    State(state): State<AppState>,
    Path((bus, DeviceIdHex(id))): Path<(BusId, DeviceIdHex)>,
) -> axum::response::Response {
    let addr = OtaAddress::new(bus, id);
    match state.ota_clients.lock().remove(&addr) {
        Some(inst) => {
            inst.abort();
            (StatusCode::OK, ">w<")
        }
        None => (StatusCode::OK, "-w-"),
    }
    .into_response()
}
