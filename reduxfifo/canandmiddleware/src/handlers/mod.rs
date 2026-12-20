use axum::{Json, http::StatusCode};

pub mod buses;
pub mod firmware;
pub mod ota;
pub mod sessions;

pub type JsonResult<T> = Result<Json<T>, (StatusCode, Json<rdxcfg_protocol::FIFOCoreError>)>;

pub fn json_result<T: serde::Serialize>(
    f: impl FnOnce() -> Result<T, fifocore::error::Error>,
) -> JsonResult<T> {
    as_json_result(f())
}

pub fn as_json_result<T: serde::Serialize>(r: Result<T, fifocore::error::Error>) -> JsonResult<T> {
    match r {
        Ok(ok) => Ok(Json(ok)),
        Err(e) => {
            let response = Json(rdxcfg_protocol::FIFOCoreError {
                error_id: e as i32,
                reason: e.message().to_owned(),
            });
            crate::log::log_error!("ReduxFIFO error in handling webserver: {e}");
            Err((StatusCode::from_u16(e.http_code()).unwrap(), response))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeviceIdHex(pub u32);
impl<'de> serde::Deserialize<'de> for DeviceIdHex {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct RatVisitor;
        impl<'de> serde::de::Visitor<'de> for RatVisitor {
            type Value = DeviceIdHex;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a hex string")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(DeviceIdHex(u32::from_str_radix(&v, 16).map_err(|_| {
                    crate::log::log_error!("Invalid session id {v}");
                    E::custom(format!("Invalid session id: {v}; expected hex string"))
                })?))
            }
        }
        deserializer.deserialize_str(RatVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::DeviceIdHex;
    use axum::{
        Router,
        body::{Body, to_bytes},
        extract::Path,
        http::{Request, StatusCode},
        routing::get,
    };
    use tower::ServiceExt as _;

    async fn echo_hex(Path(DeviceIdHex(id)): Path<DeviceIdHex>) -> String {
        format!("{id:08x}")
    }

    async fn get_id(id: &str) -> (StatusCode, String) {
        let app = Router::new().route("/d/{id}", get(echo_hex));
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/d/{id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8_lossy(&body).into_owned())
    }

    #[tokio::test]
    async fn device_id_path_parses_hex() {
        assert_eq!(
            get_id("0e0010a4").await,
            (StatusCode::OK, "0e0010a4".to_owned())
        );
        // Must be read as hex (0x10), not decimal (10).
        assert_eq!(
            get_id("00000010").await,
            (StatusCode::OK, "00000010".to_owned())
        );
    }

    #[tokio::test]
    async fn device_id_path_rejects_non_hex() {
        assert_eq!(get_id("not-hex").await.0, StatusCode::BAD_REQUEST);
    }
}
