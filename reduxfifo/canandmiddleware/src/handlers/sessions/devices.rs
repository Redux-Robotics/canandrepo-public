//! `sessions/{bus}/devices/*`

use core::time::Duration;

use axum::extract::{Path, Query, State};
use fifocore::error::Error;
use rdxcfg_protocol::{DeviceListEntry, FetchSetting};
use rustc_hash::FxHashMap;
use serial_numer::SerialNumer;

use crate::handlers::{DeviceIdHex, JsonResult, json_result};
use crate::{bus_state::BusState, log::log_error, rest_server::AppState};

/// `sessions/{bus}/devices/list`
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(bus_id): Path<u16>,
) -> JsonResult<Vec<DeviceListEntry>> {
    json_result(|| {
        let bus_sessions = state.bus_sessions.lock();
        if let Some(state) = bus_sessions.get(&bus_id) {
            Ok(state.known_devices())
        } else {
            super::open_bus_inner(bus_sessions, &state, bus_id)?;
            Ok(Vec::new())
        }
    })
}

/// `sessions/{bus}/devices/clear`
pub(crate) async fn clear(
    State(state): State<AppState>,
    Path(bus_id): Path<u16>,
) -> JsonResult<()> {
    json_result(|| {
        let mut bus_sessions = state.bus_sessions.lock();
        let Some(state) = bus_sessions.get_mut(&bus_id) else {
            return Err(Error::InvalidOrClosedBus);
        };
        state.clear_known_devices();
        Ok(())
    })
}

/// `sessions/{bus}/devices/{device_id}/arbitrate?serial=`
pub(crate) async fn arbitrate(
    State(state): State<AppState>,
    Path((bus_id, DeviceIdHex(device_id))): Path<(u16, DeviceIdHex)>,
    Query(ArbDeviceQuery {
        serial: SerialNumerKey(serial_numer),
    }): Query<ArbDeviceQuery>,
) -> JsonResult<()> {
    json_result(|| {
        let mut bus_sessions = state.bus_sessions.lock();
        let state = bus_state(&mut bus_sessions, bus_id)?;

        state.arbitrate(device_id, serial_numer).map_err(|e| {
            log_error!("Couldn't arbitrate ids on {device_id:08x}: {e}!");
            e
        })
    })
}

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct ArbDeviceQuery {
    serial: SerialNumerKey,
}

/// `sessions/{bus}/devices/{device}/blink?r=1`
pub(crate) async fn blink(
    State(state): State<AppState>,
    Path((bus_id, DeviceIdHex(device_id))): Path<(u16, DeviceIdHex)>,
    Query(BlinkQuery { r: value }): Query<BlinkQuery>,
) -> JsonResult<()> {
    json_result(|| {
        let mut bus_sessions = state.bus_sessions.lock();
        let state = bus_state(&mut bus_sessions, bus_id)?;

        state.blink(device_id, value).map_err(|e| {
            log_error!("Couldn't blink LED: {e}");
            e
        })
    })
}

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct BlinkQuery {
    r: u8,
}

/// `sessions/{bus}/devices/{device}/set_id?id={u8}`
pub(crate) async fn set_id(
    State(state): State<AppState>,
    Path((bus_id, DeviceIdHex(device_id))): Path<(u16, DeviceIdHex)>,
    Query(SetIdQuery { id: new_id }): Query<SetIdQuery>,
) -> JsonResult<()> {
    json_result(|| {
        let mut bus_sessions = state.bus_sessions.lock();
        let state = bus_state(&mut bus_sessions, bus_id)?;
        state.set_id(device_id, new_id).map_err(|e| {
            log_error!("Couldn't set device ID on {device_id:08x}: {e}!");
            e
        })
    })
}

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct SetIdQuery {
    id: u8,
}

/// `sessions/{bus}/devices/{device}/fetch_setting?index={u8}`
pub(crate) async fn fetch_setting(
    State(state): State<AppState>,
    Path((bus_id, DeviceIdHex(device_id))): Path<(u16, DeviceIdHex)>,
    Query(FetchSettingQuery { index, wait }): Query<FetchSettingQuery>,
) -> JsonResult<Option<FetchSetting>> {
    let _ = json_result(|| {
        let mut bus_sessions = state.bus_sessions.lock();
        let state = bus_state(&mut bus_sessions, bus_id)?;
        state.send_fetch_setting(device_id, index).map_err(|e| {
            log_error!("Couldn't fetch setting on {device_id:08x}: {e}!");
            e
        })
    })?;

    tokio::time::sleep(Duration::from_millis(wait.unwrap_or(50))).await;

    json_result(|| {
        let mut bus_sessions = state.bus_sessions.lock();
        Ok(bus_sessions
            .get_mut(&bus_id)
            .and_then(|bus_state| bus_state.setting_cache(device_id, index)))
    })
}

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct FetchSettingQuery {
    index: u8,
    wait: Option<u64>,
}

pub(crate) async fn set_name(
    State(state): State<AppState>,
    Path((bus_id, DeviceIdHex(device_id))): Path<(u16, DeviceIdHex)>,
    Query(SetNameQuery { name, wait }): Query<SetNameQuery>,
) -> JsonResult<()> {
    let _ = json_result(|| {
        let mut bus_sessions = state.bus_sessions.lock();
        let state = bus_state(&mut bus_sessions, bus_id)?;
        state.send_set_name(device_id, &name).map_err(|e| {
            log_error!("Couldn't set device name on {device_id:08x}: {e}!");
            e
        })
    })?;

    tokio::time::sleep(Duration::from_millis(wait.unwrap_or(50))).await;
    Ok(axum::Json(()))
}

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct SetNameQuery {
    name: String,
    wait: Option<u64>,
}

pub(crate) async fn reboot(
    State(state): State<AppState>,
    Path((bus_id, DeviceIdHex(device_id))): Path<(u16, DeviceIdHex)>,
    Query(RebootQuery { bootloader }): Query<RebootQuery>,
) -> JsonResult<()> {
    let bootloader = bootloader.unwrap_or(false);
    json_result(|| {
        let mut bus_sessions = state.bus_sessions.lock();
        let state = bus_state(&mut bus_sessions, bus_id)?;
        state.send_reboot(device_id, bootloader).map_err(|e| {
            log_error!("Couldn't send reboot on {device_id:08x}: {e}!");
            e
        })
    })
}

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct RebootQuery {
    bootloader: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SerialNumerKey(pub SerialNumer);
impl<'de> serde::Deserialize<'de> for SerialNumerKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct RatVisitor;
        impl<'de> serde::de::Visitor<'de> for RatVisitor {
            type Value = SerialNumerKey;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a valid serial number")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                serial_numer::SerialNumer::from_readable_str(v, true)
                    .map(SerialNumerKey)
                    .ok_or_else(|| E::custom(format!("Invalid serial {v}")))
            }
        }
        deserializer.deserialize_str(RatVisitor)
    }
}

fn bus_state<'a>(
    bus_sessions: &'a mut parking_lot::MutexGuard<'_, FxHashMap<u16, BusState>>,
    bus_id: u16,
) -> Result<&'a mut BusState, Error> {
    bus_sessions
        .get_mut(&bus_id)
        .ok_or(Error::InvalidOrClosedBus)
}
