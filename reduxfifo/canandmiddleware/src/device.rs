use std::time::{Duration, Instant};

use fifocore::ReduxFIFOMessage;
use rdxcfg_protocol::{
    InConflict, ReduxDeviceClass, ReduxDeviceKey, ReduxDeviceType, ReduxDeviceVariant,
    UnknownDevice,
};
use rustc_hash::FxHashMap;
use serial_numer::{ProductId, SerialNumer};

use crate::cmsg;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictPacket {
    serial: SerialNumer,
    timestamp: Instant,
}

impl ConflictPacket {
    /// conflict packets can be up to 2.5 seconds old
    pub fn current(&self, ts: Instant) -> bool {
        self.timestamp + Duration::from_millis(2500) > ts
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct DeviceName {
    name0: Option<[u8; 6]>,
    name1: Option<[u8; 6]>,
    name2: Option<[u8; 6]>,
}

impl DeviceName {
    pub fn name(&self) -> Option<String> {
        let name0 = self.name0?;
        let name1 = self.name1?;
        let name2 = self.name2?;

        let s: Vec<u8> = name0
            .iter()
            .chain(name1.iter())
            .chain(name2.iter())
            .take_while(|v| **v != 0)
            .copied()
            .collect();
        Some(String::from_utf8_lossy(&s).into_owned())
    }
}

/// collection of information about a specific can id
#[derive(Debug, PartialEq, Clone)]
pub struct Device {
    id: ReduxDeviceKey,
    // used to determine exact product sku
    serial_numer: Option<SerialNumer>,
    // most recent active packet
    // used to determine presence
    most_recent_active: Option<Instant>,

    firmware_version: Option<cmsg::FirmwareVersion>,
    device_type: Option<u16>,
    bootloader: bool,
    setting_cache: FxHashMap<u8, [u8; 6]>,

    conflict_packets: Vec<ConflictPacket>,
    authorized_serial: Option<SerialNumer>,
}

impl Device {
    /// new
    pub fn new(id: ReduxDeviceKey) -> Self {
        Self {
            id,
            serial_numer: None,
            most_recent_active: None,
            firmware_version: None,
            device_type: None,
            bootloader: false,
            setting_cache: FxHashMap::default(),
            conflict_packets: Vec::new(),
            authorized_serial: None,
        }
    }

    pub fn setting_cache(&self) -> &FxHashMap<u8, [u8; 6]> {
        &self.setting_cache
    }

    pub fn setting_cache_mut(&mut self) -> &mut FxHashMap<u8, [u8; 6]> {
        &mut self.setting_cache
    }

    pub fn serial_numer(&self) -> Option<SerialNumer> {
        self.serial_numer
    }

    /// update the last seen
    fn update_recent_active(&mut self, ts: Instant) {
        self.most_recent_active = Some(self.most_recent_active.map_or(ts, |v| ts.max(v)));
    }

    pub fn set_arb_serial(&mut self, serial: SerialNumer) {
        if !(serial.is_zero() || serial.is_unset()) {
            self.authorized_serial = Some(serial);
        } else {
            self.authorized_serial = None;
        }
    }

    /// called whenever an id is set on an authorized device
    pub fn set_arb_serial_as_diff_id(&mut self) {
        if let Some(serial) = self.authorized_serial {
            self.conflict_packets.retain(|s| s.serial != serial);
        }
        self.authorized_serial = None;
    }

    /// Handle an incoming message intended for this device.
    pub fn handle_msg(&mut self, msg: &ReduxFIFOMessage) {
        let now = Instant::now();
        let mut is_conflict_packet = false;
        if let Some(device_msg) = cmsg::ReceivedMessage::parse(msg) {
            match device_msg {
                cmsg::ReceivedMessage::CanIdError(addr_value) => {
                    // this is a conflict.
                    is_conflict_packet = true;
                    let serial = addr_value.into();
                    if self
                        .conflict_packets
                        .iter_mut()
                        .find_map(|p| {
                            if p.serial == serial {
                                p.timestamp = p.timestamp.max(now);
                                Some(())
                            } else {
                                None
                            }
                        })
                        .is_none()
                    {
                        self.conflict_packets.push(ConflictPacket {
                            serial,
                            timestamp: now,
                        });
                    }
                }
                cmsg::ReceivedMessage::Enumerate {
                    serial,
                    is_bootloader,
                } => {
                    self.serial_numer = Some(serial);
                    self.bootloader = is_bootloader;
                }
                cmsg::ReceivedMessage::ReportSetting {
                    recv,
                    address,
                    data,
                    flags,
                } => {
                    match recv {
                        cmsg::ReceivedReportSetting::SerialNumer(serial_numer) => {
                            self.serial_numer = Some(serial_numer);
                        }
                        cmsg::ReceivedReportSetting::FirmwareVersion(firmware_version) => {
                            self.firmware_version = Some(firmware_version);
                        }
                        cmsg::ReceivedReportSetting::DeviceType(device_type) => {
                            self.device_type = Some(device_type);
                        }
                        cmsg::ReceivedReportSetting::Other => {}
                    }
                    if flags.set_success() || !matches!(recv, cmsg::ReceivedReportSetting::Other) {
                        // really old canandmags have slightly differing semantics so we always trust advertised serial/fw/device type.
                        // all redux devices will only broadcast valid data for those setting indexes anyway
                        self.setting_cache.insert(address as u8, data);
                    }
                }
            }
        }
        if !is_conflict_packet {
            self.update_recent_active(now);
        }
    }

    /// update the conflict packets
    pub fn poll(&mut self, ts: Instant) {
        self.conflict_packets.retain(|ent| ent.current(ts));
    }

    /// is it on bus?
    pub fn still_on_bus(&mut self, ts: Instant) -> bool {
        !self.conflict_packets.is_empty()
            || self
                .most_recent_active
                .map_or(false, |t| (ts - t) <= Duration::from_secs(2))
    }

    pub fn dev_type(&self, ts: Instant) -> ReduxDeviceType {
        // if we're in conflict, we're in conflict.
        if self.conflict_packets.iter().any(|ent| ent.current(ts)) {
            return ReduxDeviceType::InConflict(InConflict {
                dev_id: self.id,
                devices_detected: self.conflict_packets.iter().map(|ent| ent.serial).collect(),
                authorized: self.authorized_serial,
            });
        }

        let Some(serial) = self.serial_numer else {
            // our ability to guess is greatly limited now
            if self.id.dev_type == ReduxDeviceClass::Encoder {
                // really old canandmags don't support enumerate
                return ReduxDeviceType::Canandmag(ReduxDeviceVariant::Legacy);
            } else {
                return ReduxDeviceType::NotSure(self.id.dev_type);
            }
        };

        if self.bootloader {
            return match serial.product_id() {
                ProductId::Encoder => ReduxDeviceType::Canandmag(ReduxDeviceVariant::Bootloader),
                ProductId::Gyro => ReduxDeviceType::Canandgyro(ReduxDeviceVariant::Bootloader),
                ProductId::Sandworm => ReduxDeviceType::Canandcolor(ReduxDeviceVariant::Bootloader),
                ProductId::Nitrate => ReduxDeviceType::Nitrate(ReduxDeviceVariant::Bootloader),
                _ => ReduxDeviceType::Unknown(UnknownDevice {
                    dev_class: self.id.dev_type,
                    serial,
                }),
            };
        }

        match serial.product_id() {
            ProductId::Encoder => ReduxDeviceType::Canandmag(ReduxDeviceVariant::Legacy),
            ProductId::Gyro => ReduxDeviceType::Canandgyro(ReduxDeviceVariant::Legacy),
            ProductId::Sandworm => ReduxDeviceType::Canandcolor(ReduxDeviceVariant::Legacy),
            ProductId::Nitrate => ReduxDeviceType::Nitrate(ReduxDeviceVariant::Fd),
            _ => ReduxDeviceType::Unknown(UnknownDevice {
                dev_class: self.id.dev_type,
                serial,
            }),
        }
    }

    pub fn in_conflict(&self) -> bool {
        !self.conflict_packets.is_empty()
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_device_type() {
        serde_json::to_string(&ReduxDeviceType::InConflict(InConflict {
            dev_id: ReduxDeviceKey {
                dev_type: ReduxDeviceClass::ColorDistanceSensor,
                dev_id: 15,
            },
            devices_detected: vec![SerialNumer::new([1, 2, 3, 4, 5, 6])],
            authorized: None,
        }))
        .unwrap();
    }
}
