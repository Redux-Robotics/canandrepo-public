use crate::bus_state::{self, BusState};
use crate::handlers::{JsonResult, json_result};
use crate::rest_server::AppState;
use axum::extract::{Path, State};
use fifocore::{ReduxFIFOSessionConfig, error::Error};
use rustc_hash::FxHashMap;

pub mod devices;

pub(crate) fn open_bus_inner<'a>(
    mut bus_sessions: parking_lot::MutexGuard<'a, FxHashMap<u16, BusState>>,
    state: &AppState,
    bus_id: u16,
) -> Result<(), Error> {
    let config = ReduxFIFOSessionConfig::new(0x0e0000, 0xff0000);
    let session = state.fifocore.open_managed_session(bus_id, 256, config)?;
    let (start_send, start_gate) = tokio::sync::oneshot::channel();

    let task = tokio::task::spawn(bus_state::bus_session(
        start_gate,
        session,
        state.bus_sessions.clone(),
    ));
    bus_sessions.insert(bus_id, BusState::new(task, state.fifocore.clone(), bus_id));
    drop(bus_sessions);
    let _ = start_send.send(());
    Ok(())
}

/// `sessions/open/{bus}`
pub(crate) async fn open_bus(
    State(state): State<AppState>,
    Path(bus_id): Path<u16>,
) -> JsonResult<()> {
    json_result(|| {
        if !state.fifocore.buses().contains(&bus_id) {
            return Err(Error::InvalidOrClosedBus);
        };
        let bus_sessions = state.bus_sessions.lock();
        if bus_sessions.contains_key(&bus_id) {
            Ok(())
        } else {
            open_bus_inner(bus_sessions, &state, bus_id)
        }
    })
}

/// `sessions/close/{bus}`
pub(crate) async fn close_bus(
    State(state): State<AppState>,
    Path(bus_id): Path<u16>,
) -> JsonResult<()> {
    let mut bus_sessions = state.bus_sessions.lock();
    drop(bus_sessions.remove(&bus_id));
    Ok(axum::Json(()))
}

/// `sessions/{bus}/enumerate`
pub(crate) async fn enumerate_bus(
    State(state): State<AppState>,
    Path(bus_id): Path<u16>,
) -> JsonResult<()> {
    json_result(|| {
        let mut bus_sessions = state.bus_sessions.lock();
        let Some(state) = bus_sessions.get_mut(&bus_id) else {
            return Err(Error::InvalidOrClosedBus);
        };
        state.enumerate()?;
        Ok(())
    })
}
