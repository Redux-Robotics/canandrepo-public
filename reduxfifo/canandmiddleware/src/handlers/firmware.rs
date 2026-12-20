use axum::Json;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use rdxota_manifest::FwManifest;

use crate::rest_server::AppState;

/// `GET /firmware/schema.json`
pub(crate) async fn schema_handler(State(state): State<AppState>) -> Json<FwManifest> {
    Json(state.fw_store.manifest().clone())
}

/// `GET /firmware/{*path}`
pub(crate) async fn file_handler(
    State(state): State<AppState>,
    Path(path): Path<String>,
) -> Response {
    let Some(resolved) = state.fw_store.resolve_path(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    match tokio::fs::read(&resolved).await {
        Ok(bytes) => {
            let content_type = match resolved.extension().and_then(|e| e.to_str()) {
                Some("json") => "application/json",
                _ => "application/octet-stream",
            };
            (StatusCode::OK, [(header::CONTENT_TYPE, content_type)], bytes).into_response()
        }
        Err(e) => {
            crate::log::log_error!("Could not read firmware file {}: {e}", resolved.display());
            StatusCode::NOT_FOUND.into_response()
        }
    }
}
