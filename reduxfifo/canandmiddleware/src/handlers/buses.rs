use axum::extract::Query;
use axum::extract::State;
use axum::response::Json;
use fifocore::error::Error;
use rdxcfg_protocol::BusEntry;
use rdxcfg_protocol::BusOpenSuccess;
use rdxcfg_protocol::ListBuses;
use rustc_hash::FxHashMap;

use crate::handlers::{JsonResult, json_result};
use crate::rest_server::AppState;

/// List available `/buses`
pub(crate) async fn list(State(state): State<AppState>) -> Json<ListBuses> {
    Json(state.fifocore.with_buses(|buses| {
        let mut buses = buses
            .iter()
            .map(|(&id, ent)| BusEntry {
                id,
                params: ent.params().to_string(),
                id_cache: ent.id_cache().0.into_iter().collect(),
            })
            .collect::<Vec<_>>();
        buses.sort_by(|a, b| a.id.cmp(&b.id));

        ListBuses {
            buses,
            time_now: fifocore::timebase::now_ns(),
            time_mono: fifocore::timebase::monotonic_ns(),
        }
    }))
}

/// Opens a bus from parameters, and return its id on success.
///
/// `/buses/open?params=...` where `params` is the bus open params
pub(crate) async fn open(
    State(state): State<AppState>,
    Query(params): Query<FxHashMap<String, String>>,
) -> JsonResult<BusOpenSuccess> {
    json_result(|| {
        let Some(bus_name) = params.get("params") else {
            return Err(Error::InvalidBusParams);
        };
        state
            .fifocore
            .open_or_get_bus(bus_name)
            .map(|id| BusOpenSuccess {
                id,
                params: bus_name.to_owned(),
            })
    })
}

/// List detected available buses.
pub(crate) async fn available(State(state): State<AppState>) -> JsonResult<Vec<String>> {
    json_result(|| Ok(state.fifocore.available_buses()))
}
