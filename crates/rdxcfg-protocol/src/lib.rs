//! Redux Configurator types

use std::collections::btree_map::BTreeMap;

use first_can_id::FirstCanId;
use serde::{Serialize, Deserialize};
use serial_numer::SerialNumer;

/// Returned from `/buses`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListBuses {
    pub buses: Vec<BusEntry>,
    pub time_now: i64,
    pub time_mono: i64,
}

/// Bus entry within `/buses`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusEntry {
    /// bus number
    pub id: u16,
    /// params string
    pub params: String,
    /// known ids and their last seen
    #[serde(
        serialize_with = "BusEntry::serialize_cache",
        deserialize_with = "BusEntry::deserialize_cache"
    )]
    pub id_cache: BTreeMap<u32, u64>,
}

impl BusEntry {
    fn serialize_cache<S>(map: &BTreeMap<u32, u64>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut seq = serializer.serialize_map(Some(map.len()))?;
        for (k, v) in map.iter() {
            seq.serialize_entry(&format!("{k:08x}"), v)?;
        }
        seq.end()
    }

    fn deserialize_cache<'de, D>(de: D) -> Result<BTreeMap<u32, u64>, D::Error>
        where 
            D: serde::Deserializer<'de>,
    {
        Ok(<BTreeMap<String, u64>>::deserialize(de)?
            .into_iter()
            .filter_map(|(s, v)| {
                Some((u32::from_str_radix(&s, 16).ok()?, v))
            })
            .collect())
    }
}

/// Returned via `/sessions/{bus}/devices/list`
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeviceListEntry {
    /// Device key
    pub key: ReduxDeviceKey,
    /// Device type
    pub device: ReduxDeviceType,
    /// Device serial number, if known
    #[serde(default)]
    pub serial: Option<SerialNumer>,
}


/// Returned via `/buses/open`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusOpenSuccess {
    pub id: u16,
    pub params: String,
}

/// Returned in errors
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FIFOCoreError {
    /// Error id (numerical)
    pub error_id: i32,
    /// Error reason
    pub reason: String,
}

/// Broad device types as typically inferred from the device type code in the FRC can spec
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ReduxDeviceClass {
    /// Encoders (id 7)
    Encoder,
    /// Gyroscopes (id 4)
    Gyroscope,
    /// Motor controllers (id 2)
    MotorController,
    /// Color/distance sensors (id 6)
    ColorDistanceSensor,
    /// Other devices
    Other(u8),
}

impl From<ReduxDeviceClass> for first_can_id::DeviceType {
    fn from(value: ReduxDeviceClass) -> Self {
        match value {
            ReduxDeviceClass::Encoder => Self::Encoder,
            ReduxDeviceClass::Gyroscope => Self::GyroSensor,
            ReduxDeviceClass::MotorController => Self::MotorController,
            ReduxDeviceClass::ColorDistanceSensor => Self::DistanceSensor,
            ReduxDeviceClass::Other(v) => Self::from_u8(v)
        }
    }
}

impl core::fmt::Display for ReduxDeviceClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}


/// Device type + device id
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct ReduxDeviceKey {
    pub dev_type: ReduxDeviceClass,
    pub dev_id: u8,
}

impl From<FirstCanId> for ReduxDeviceKey {
    fn from(value: FirstCanId) -> Self {
        let device_type = match value.device_type() {
            first_can_id::DeviceType::MotorController => ReduxDeviceClass::MotorController,
            first_can_id::DeviceType::GyroSensor => ReduxDeviceClass::Gyroscope,
            first_can_id::DeviceType::DistanceSensor => ReduxDeviceClass::ColorDistanceSensor,
            first_can_id::DeviceType::Encoder => ReduxDeviceClass::Encoder,
            other => ReduxDeviceClass::Other(other.as_u8()),
        };

        Self {
            dev_type: device_type,
            dev_id: value.device_number(),
        }
    }
}

impl ReduxDeviceKey {
    pub fn pretty_str(&self) -> String {
        format!("{:?}:{}", self.dev_type, self.dev_id)
    }

    pub fn id(&self) -> first_can_id::FirstCanId {
        first_can_id::FirstCanId::build(
            self.dev_type.into(),
            first_can_id::Manufacturer::Redux,
            0x0,
            self.dev_id,
        )
    }
}

/// Device variant (determined from enumerate packet)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReduxDeviceVariant {
    /// Not (8+ Mbps) FD-capable
    Legacy,
    /// Bootloader mode (universal)
    Bootloader,
    /// 8+ Mbps FD-capable
    Fd,
}

impl ReduxDeviceVariant {
    pub fn name(&self, dev_name: &str, has_legacy: bool) -> String {
        match self {
            Self::Legacy => dev_name.to_string(),
            Self::Bootloader => format!("{dev_name} Bootloader"),
            Self::Fd => if has_legacy {
                format!("{dev_name}-FD")
            } else {
                dev_name.to_string()
            }
        }
    }
}

/// Somehow unknown device
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnknownDevice {
    /// device class
    pub dev_class: ReduxDeviceClass,
    /// serial number
    pub serial: SerialNumer,
}

impl UnknownDevice {
    pub fn name(&self) -> String {
        format!("Unknown Redux {:?} device (serial {})", self.dev_class, self.serial)
    }
}


/// Known device type
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum ReduxDeviceType {
    /// we have no idea what it is, but we know it's in can id conflict
    InConflict(InConflict),
    /// we don't have a serial numer yet
    NotSure(ReduxDeviceClass),
    Canandmag(ReduxDeviceVariant),
    Canandcolor(ReduxDeviceVariant),
    Canandgyro(ReduxDeviceVariant),
    Nitrate(ReduxDeviceVariant),
    Unknown(UnknownDevice),
}

impl ReduxDeviceType {
    pub fn name(&self) -> String {
        match self {
            Self::InConflict(in_conflict) => in_conflict.name(),
            Self::NotSure(dev_class) => format!("Unknown {dev_class:?} device"),
            Self::Canandmag(variant) => variant.name("Canandmag", true),
            Self::Canandcolor(variant) => variant.name("Canandcolor", true),
            Self::Canandgyro(variant) => variant.name("Canandgyro", true),
            Self::Nitrate(variant) => variant.name("Nitrate", false),
            Self::Unknown(unknown) => unknown.name(),
        }
    }
    pub const fn in_conflict(&self) -> bool {
        matches!(self, ReduxDeviceType::InConflict(..))
    }
    pub fn is_bootloader(&self) -> bool {
        matches!(self, 
            // we don't actually know; as bootloader conflicts are possible
            Self::Canandmag(redux_device_variant) |
            Self::Canandcolor(redux_device_variant) |
            Self::Canandgyro(redux_device_variant) |
            Self::Nitrate(redux_device_variant) if *redux_device_variant == ReduxDeviceVariant::Bootloader
        )
    }

    pub fn same_device(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::InConflict(a), Self::InConflict(b)) => {
                a.dev_id == b.dev_id && a.authorized == b.authorized
            }
            (Self::NotSure(a), Self::NotSure(b)) => a == b,
            (Self::Canandmag(a), Self::Canandmag(b)) |
            (Self::Canandcolor(a), Self::Canandcolor(b)) |
            (Self::Canandgyro(a), Self::Canandgyro(b)) |
            (Self::Nitrate(a), Self::Nitrate(b)) => a == b,
            (Self::Unknown(a), Self::Unknown(b)) => a == b,
            _ => false,
        }
    }
}

/// Device in conflict
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InConflict {
    /// The device in conflict
    pub dev_id: ReduxDeviceKey,
    /// The serials detected on bus
    pub devices_detected: Vec<SerialNumer>,
    /// Serial numer of the authorized device, if any
    /// This is only set by the rest API and is not detected from bus state.
    pub authorized: Option<SerialNumer>,
}

impl InConflict {
    pub fn name(&self) -> String {
        if let Some(authorized) = self.authorized {
            format!(
                "Arbitrated {:?} device {authorized} + {} others",
                self.dev_id.dev_type,
                self.devices_detected.len().saturating_sub(1)
            )
        } else {
            format!(
                "{} {:?} devices in ID conflict",
                self.devices_detected.len(),
                self.dev_id.dev_type,
            )
        }
    }
}


/// Fetch setting response
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FetchSetting {
    /// Setting index
    pub index: u8,
    /// Setting data
    pub data: [u8; 6],
}

/// OTA flash state
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
#[repr(u8)]
pub enum OtaFlashState {
    #[default]
    None = 0,
    Running = 1,
    Fail = 2,
    Abort = 3,
    Finished = 4,
}

/// OTA flash status
#[derive(Debug, Clone, PartialEq, PartialOrd, Default, serde::Serialize, serde::Deserialize)]
pub struct OtaFlashStatus {
    /// flashing state
    pub state: OtaFlashState,
    /// bytes written
    pub written: usize,
    /// percent progress
    pub pct_progress: f64,
    /// speed (bytes/s)
    pub speed: f64,
    /// error text
    pub error_text: Option<String>,
}

impl OtaFlashStatus {
    pub fn swap_state(&self, new_state: OtaFlashState, error_text: Option<String>) -> Self {
        Self {
            state: new_state,
            written: self.written,
            pct_progress: self.pct_progress,
            speed: self.speed,
            error_text,
        }
    }
}
