//! Open bus session as typically opened via `/sessions/`
use std::{
    collections::btree_map::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use fifocore::{FIFOCore, Session};
use first_can_id::{FirstCanId, Manufacturer};
use parking_lot::Mutex;
use rdxcfg_protocol::{DeviceListEntry, FetchSetting, ReduxDeviceKey};
use rustc_hash::FxHashMap;
use serial_numer::SerialNumer;
use tokio::task::JoinHandle;

use crate::{
    cmsg::{self, CanandDevice, enumerate_broadcast},
    device::Device,
    log::log_error,
};

const fn sanitize_id(id: u32) -> FirstCanId {
    FirstCanId::new(id)
        .with_api_index(0)
        .with_manufacturer(Manufacturer::Redux)
}

const fn expand<T: Copy, const N: usize, const M: usize>(v: [T; N], p: T) -> [T; M] {
    assert!(M > N);
    let mut dest = [p; M];
    dest.split_at_mut(N).0.copy_from_slice(&v);
    dest
}

/// Configurator bus monitor
#[derive(Debug)]
pub struct BusState {
    /// known devices
    pub devices: BTreeMap<ReduxDeviceKey, Device>,
    pub task: JoinHandle<()>,
    pub fifocore: Arc<FIFOCore>,
    pub bus_id: u16,

    pub stale_device: Option<ReduxDeviceKey>,
    pub enumerate_limiter: u32,
}

impl BusState {
    pub fn new(task: JoinHandle<()>, fifocore: Arc<FIFOCore>, bus_id: u16) -> Self {
        Self {
            devices: Default::default(),
            task,
            fifocore,
            bus_id,
            enumerate_limiter: 0,
            stale_device: None,
        }
    }

    /// Update the bus state with read buffers
    pub fn ingest_buffer(&mut self, msgs: &fifocore::ReadBuffer) {
        for msg in msgs.iter() {
            let can_id = FirstCanId::new(msg.id());
            if can_id.manufacturer() != Manufacturer::Redux {
                continue;
            }

            let device_key: ReduxDeviceKey = can_id.into();
            if let Some(stale) = self.stale_device
                && stale == device_key
            {
                // REST API has signaled that this device could be a ghost device (e.g. from can id change), so we'll ignore it this loop
                continue;
            }

            if !self.devices.contains_key(&device_key) {
                self.devices.insert(device_key, Device::new(device_key));
            }
            let Some(dev) = self.devices.get_mut(&device_key) else {
                return;
            };
            dev.handle_msg(msg);
        }
        self.stale_device = None;
    }

    /// Periodic updates to tick timers. Happens at 200 Hz
    pub fn poll(&mut self) {
        let now = Instant::now();
        self.devices.values_mut().for_each(|d| d.poll(now));
        self.devices.retain(|_, d| d.still_on_bus(now));
        if self.enumerate_limiter % 100 == 0 {
            // every half second or so we enumerate the bus.
            let _ = self.enumerate();
        }

        self.enumerate_limiter = self.enumerate_limiter.wrapping_add(1);
    }

    /// Clears known devices
    pub fn clear_known_devices(&mut self) {
        self.devices.clear();
    }

    /// Known devices
    pub fn known_devices(&self) -> Vec<DeviceListEntry> {
        let now = Instant::now();
        self.devices
            .iter()
            .map(|(k, v)| DeviceListEntry {
                key: *k,
                device: v.dev_type(now),
                serial: v.serial_numer(),
            })
            .collect()
    }

    /// arbitrate to a device
    pub fn arbitrate(
        &mut self,
        id: u32,
        serial: SerialNumer,
    ) -> Result<(), fifocore::error::Error> {
        let device = CanandDevice::new(self.bus_id, sanitize_id(id));
        self.fifocore
            .write_single(&device.can_id_arbitrate(serial))?;
        self.enumerate()?;
        // If we know the device exists, we set the known serial number of the device to the one we arbitrate with.
        if let Some(entry) = self.devices.get_mut(&device.key()) {
            entry.set_arb_serial(serial);
        }

        Ok(())
    }

    pub fn enumerate(&self) -> Result<(), fifocore::error::Error> {
        self.fifocore
            .write_single(&enumerate_broadcast(self.bus_id))
    }

    pub fn blink(&self, id: u32, value: u8) -> Result<(), fifocore::error::Error> {
        let device = CanandDevice::new(self.bus_id, sanitize_id(id));
        self.fifocore.write_single(&device.party_mode(value))?;
        Ok(())
    }

    /// update a device's id
    pub fn set_id(&mut self, id: u32, value: u8) -> Result<(), fifocore::error::Error> {
        let device = CanandDevice::new(self.bus_id, sanitize_id(id));
        let msg = device.set_setting(cmsg::SettingIndex::CanId, [value, 0, 0, 0, 0, 0]);
        self.fifocore.write_single(&msg)?;
        // If we are setting an id on an arbitrated device, we remove its serial numer from the conflict pool.
        // If we are not, we move the device from the known device pool and leave it to enumeration to pick up the device again.
        let key = device.key();
        let should_remove = self.devices.get_mut(&key).map_or(false, |entry| {
            if entry.in_conflict() {
                entry.set_arb_serial_as_diff_id();
                false
            } else {
                true
            }
        });
        if should_remove {
            drop(self.devices.remove(&key));
            self.stale_device = Some(key);
        }

        Ok(())
    }

    pub fn send_fetch_setting(&mut self, id: u32, index: u8) -> Result<(), fifocore::error::Error> {
        let device = CanandDevice::new(self.bus_id, sanitize_id(id));

        if let Some(entry) = self.devices.get_mut(&device.key()) {
            entry.setting_cache_mut().remove_entry(&index);
        }
        self.fifocore.write_single(&device.fetch_setting(index))?;
        Ok(())
    }

    pub fn send_set_name(&mut self, id: u32, name: &str) -> Result<(), fifocore::error::Error> {
        let device = CanandDevice::new(self.bus_id, sanitize_id(id));

        let mut name_buf = [0_u8; 18];
        let name_len = name.as_bytes().len().min(name_buf.len());
        name_buf[..name_len].copy_from_slice(&name.as_bytes()[..name_len]);
        let name_indexes = [
            (cmsg::SettingIndex::Name0, 0_usize),
            (cmsg::SettingIndex::Name1, 6_usize),
            (cmsg::SettingIndex::Name2, 12_usize),
        ];

        for (stg_idx, chunk_start) in name_indexes {
            let mut data = [0_u8; 6];
            data.copy_from_slice(&name_buf[chunk_start..chunk_start + 6]);
            let msg = device.set_setting(stg_idx, data);
            self.fifocore.write_single(&msg)?;
            if let Some(entry) = self.devices.get_mut(&device.key()) {
                entry.setting_cache_mut().remove_entry(&(stg_idx as u8));
            }
        }

        Ok(())
    }

    pub fn send_reboot(&mut self, id: u32, bootloader: bool) -> Result<(), fifocore::error::Error> {
        const BOOT_NORMALLY: rdxota_protocol::otav2::Command =
            rdxota_protocol::otav2::Command::SysCtl(expand(
                [rdxota_protocol::otav2::index::sysctl::BOOT_NORMALLY],
                0,
            ));
        const BOOT_TO_DFU: rdxota_protocol::otav2::Command =
            rdxota_protocol::otav2::Command::SysCtl(expand(
                [rdxota_protocol::otav2::index::sysctl::BOOT_TO_DFU],
                0,
            ));

        let device = CanandDevice::new(self.bus_id, sanitize_id(id));
        let data = if bootloader {
            BOOT_TO_DFU
        } else {
            BOOT_NORMALLY
        };
        let msg = device.ota_to_device(data.into());
        self.fifocore.write_single(&msg)?;
        self.devices.remove(&device.key());

        Ok(())
    }

    pub fn setting_cache(&self, id: u32, index: u8) -> Option<FetchSetting> {
        let device = CanandDevice::new(self.bus_id, sanitize_id(id));
        self.devices
            .get(&device.key())?
            .setting_cache()
            .get(&index)
            .map(|entry| FetchSetting {
                index,
                data: *entry,
            })
    }
}

/// Bus session monitor task
pub async fn bus_session(
    start_gate: tokio::sync::oneshot::Receiver<()>,
    session: Session,
    bus_sessions: Arc<Mutex<FxHashMap<u16, BusState>>>,
) {
    // we need to wait for the bus session map to be populated before the actual logic of this task starts.
    let _ = start_gate.await;

    let bus = session.session().bus_id();
    let mut buffer = session.read_buffer(256);
    let mut interval = tokio::time::interval(Duration::from_millis(5));
    loop {
        interval.tick().await;

        if let Err(e) = session.read_barrier(&mut buffer) {
            log_error!("[ReduxCore] Read session failed: {e}");
            return;
        }
        let mut bus_ses = bus_sessions.lock();
        let Some(state) = bus_ses.get_mut(&bus) else {
            return;
        };
        state.ingest_buffer(&buffer);
        state.poll();
        drop(bus_ses);
    }
}
