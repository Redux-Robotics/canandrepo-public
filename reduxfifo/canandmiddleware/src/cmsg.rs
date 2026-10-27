//! Smol canandmessage subset
//!

use fifocore::{BusId, ReduxFIFOMessage};
use first_can_id::{FirstCanId, Manufacturer};
use rdxcfg_protocol::ReduxDeviceKey;
use serial_numer::SerialNumer;

pub const REDUX_BROADCAST_ENUMERATE: FirstCanId =
    FirstCanId::new(0).with_manufacturer(Manufacturer::Redux);

const fn expand<T: Copy, const N: usize, const M: usize>(v: [T; N], p: T) -> [T; M] {
    assert!(M > N);
    let mut dest = [p; M];
    dest.split_at_mut(N).0.copy_from_slice(&v);
    dest
}

fn truncate<T: Copy, const N: usize, const M: usize>(v: [T; N]) -> [T; M] {
    assert!(M <= N);
    let mut maybe = [core::mem::MaybeUninit::uninit(); M];
    let mut i = 0;
    while i < M {
        let _ = maybe[i].write(v[i]);
        i += 1;
    }
    let transposed: core::mem::MaybeUninit<[T; M]> = maybe.into();
    unsafe { transposed.assume_init() }
}

const fn message<const N: usize>(
    bus_id: BusId,
    message_id: FirstCanId,
    data: [u8; N],
) -> ReduxFIFOMessage {
    ReduxFIFOMessage::id_data(bus_id, message_id.as_u32(), expand(data, 0), N as _, 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanandDevice {
    pub bus_id: BusId,
    pub id: FirstCanId,
}

impl CanandDevice {
    pub const fn new(bus_id: BusId, device_id: FirstCanId) -> Self {
        Self {
            bus_id,
            id: device_id
                .with_api_index(0)
                .with_manufacturer(Manufacturer::Redux),
        }
    }

    pub const fn message<const N: usize>(
        &self,
        index: MessageIndex,
        data: [u8; N],
    ) -> ReduxFIFOMessage {
        message(self.bus_id, self.id.with_api_index(index as u16), data)
    }

    pub const fn can_id_arbitrate(&self, serial: SerialNumer) -> ReduxFIFOMessage {
        self.message(MessageIndex::CanIdArbitrate, serial.into_msg_padded())
    }

    pub const fn party_mode(&self, level: u8) -> ReduxFIFOMessage {
        self.message(MessageIndex::PartyMode, [level])
    }

    pub const fn set_setting(&self, index: SettingIndex, data: [u8; 6]) -> ReduxFIFOMessage {
        self.message(
            MessageIndex::SetSetting,
            [
                index as u8,
                data[0],
                data[1],
                data[2],
                data[3],
                data[4],
                data[5],
                0,
            ],
        )
    }

    pub const fn fetch_setting(&self, index: u8) -> ReduxFIFOMessage {
        self.message(
            MessageIndex::SettingCommand,
            [SettingCommand::FetchSettingValue as u8, index],
        )
    }

    pub const fn ota_to_device(&self, data: [u8; 8]) -> ReduxFIFOMessage {
        self.message(MessageIndex::OtaToDevice, data)
    }

    pub fn key(&self) -> ReduxDeviceKey {
        self.id.into()
    }
}

pub const fn enumerate_broadcast(bus_id: BusId) -> ReduxFIFOMessage {
    message(bus_id, REDUX_BROADCAST_ENUMERATE, [])
}

#[repr(u8)]
#[derive(
    Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum SettingIndex {
    #[doc = "CAN Device ID"]
    CanId = 0,
    #[doc = "device_name[0:5]"]
    Name0 = 1,
    #[doc = "device_name[6:11]"]
    Name1 = 2,
    #[doc = "device_name[12:17]"]
    Name2 = 3,
    #[doc = "Serial number"]
    SerialNumber = 5,
    #[doc = "Firmware version"]
    FirmwareVersion = 6,
    #[doc = "Device-specific chicken bits"]
    ChickenBits = 7,
    #[doc = "Device-specific type identifier"]
    DeviceType = 8,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord)]
pub enum SettingCommand {
    #[doc = "Fetch all settings from device via a series of :ref:`report setting<msg_report_setting>` messages of all indexes"]
    FetchSettings = 0,
    #[doc = "Reset all resettanble settings to factory default, and broadcast all setting values via\n:ref:`report setting<msg_report_setting>` messages.\n"]
    ResetFactoryDefault = 1,
    #[doc = "Requests to fetch a single setting from device, with its value reported via the \n:ref:`report setting<msg_report_setting>` message. \n\nThis requires the use of the second byte to specify the setting index to fetch."]
    FetchSettingValue = 2,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct SettingReportFlags(pub u8);

impl SettingReportFlags {
    pub const fn from_bitfield(field: u8) -> Self {
        Self(field)
    }
    pub fn new(set_success: bool, commit_success: bool) -> Self {
        let mut blank = Self(0);
        blank.set_set_success(set_success);
        blank.set_commit_success(commit_success);
        blank
    }
    #[doc = "Gets Whether the setting set/fetch was successful"]
    pub fn set_success(&self) -> bool {
        self.get_index(0u32)
    }
    #[doc = "Sets Whether the setting set/fetch was successful"]
    pub fn set_set_success(&mut self, value: bool) {
        self.set_index(0u32, value)
    }
    #[doc = "Gets Whether the setting synch commit was successful"]
    pub fn commit_success(&self) -> bool {
        self.get_index(1u32)
    }
    #[doc = "Sets Whether the setting synch commit was successful"]
    pub fn set_commit_success(&mut self, value: bool) {
        self.set_index(1u32, value)
    }
    fn set_index(&mut self, idx: u32, value: bool) {
        let mask: u8 = !((1u8).checked_shl(idx).unwrap_or(0));
        self.0 = (self.0 & mask) | (value as u8).checked_shl(idx).unwrap_or(0);
    }
    fn get_index(&self, idx: u32) -> bool {
        (self.0.checked_shr(idx).unwrap_or(0) & 0b1) != 0
    }
}

#[derive(Debug)]
pub enum ReceivedMessage {
    #[doc = "can id conflict tx packet"]
    #[doc = "Device-unique value that can be used during arbitration"]
    CanIdError([u8; 8]),
    #[doc = "Device enumerate response"]
    Enumerate {
        #[doc = "Device-unique serial number"]
        serial: SerialNumer,
        #[doc = "Device is in bootloader."]
        is_bootloader: bool,
    },
    #[doc = "setting value report from device"]
    ReportSetting {
        recv: ReceivedReportSetting,
        address: u8,
        data: [u8; 6],
        flags: SettingReportFlags,
    },
}

impl ReceivedMessage {
    pub fn parse(msg: &ReduxFIFOMessage) -> Option<Self> {
        let id = FirstCanId::new(msg.id());
        if id.manufacturer() != Manufacturer::Redux
            || id.device_type() == first_can_id::DeviceType::Broadcast
        {
            return None;
        }

        Some(match MessageIndex::try_from(id.api_index()).ok()? {
            MessageIndex::CanIdError => {
                if msg.data_size != 8 {
                    return None;
                }
                Self::CanIdError(truncate(msg.data))
            }
            MessageIndex::Enumerate => {
                if msg.data_size != 8 {
                    return None;
                }

                Self::Enumerate {
                    serial: SerialNumer::new(truncate(msg.data)),
                    is_bootloader: msg.data[6] & 0b1 != 0,
                }
            }
            MessageIndex::ReportSetting => {
                if msg.data_size < 8 {
                    return None;
                }
                const SERIAL_NUMER: u8 = SettingIndex::SerialNumber as u8;
                const FIRMWARE_VERSION: u8 = SettingIndex::FirmwareVersion as u8;
                const DEVICE_TYPE: u8 = SettingIndex::DeviceType as u8;

                let data: [u8; 6] = msg.data[1..7].try_into().unwrap();
                let recv = match msg.data[0] {
                    SERIAL_NUMER => ReceivedReportSetting::SerialNumer(SerialNumer::new(data)),
                    FIRMWARE_VERSION => ReceivedReportSetting::FirmwareVersion(FirmwareVersion {
                        firmware_patch: data[0],
                        firmware_minor: data[1],
                        firmware_year: u16::from_le_bytes([data[2], data[3]]),
                    }),
                    DEVICE_TYPE => {
                        ReceivedReportSetting::DeviceType(u16::from_le_bytes([data[0], data[1]]))
                    }
                    _ => ReceivedReportSetting::Other,
                };

                Self::ReportSetting {
                    recv,
                    address: msg.data[0],
                    data,
                    flags: SettingReportFlags(msg.data[7]),
                }
            }
            _ => {
                return None;
            }
        })
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u16)]
pub enum MessageIndex {
    CanIdArbitrate = 0,
    CanIdError = 1,
    SettingCommand = 2,
    SetSetting = 3,
    ReportSetting = 4,
    Status = 6,
    PartyMode = 7,
    OtaData = 8,
    OtaToHost = 9,
    OtaToDevice = 10,
    Enumerate = 11,
}
impl TryFrom<u16> for MessageIndex {
    type Error = ();
    fn try_from(v: u16) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(MessageIndex::CanIdArbitrate),
            1 => Ok(MessageIndex::CanIdError),
            11 => Ok(MessageIndex::Enumerate),
            8 => Ok(MessageIndex::OtaData),
            10 => Ok(MessageIndex::OtaToDevice),
            9 => Ok(MessageIndex::OtaToHost),
            7 => Ok(MessageIndex::PartyMode),
            4 => Ok(MessageIndex::ReportSetting),
            2 => Ok(MessageIndex::SettingCommand),
            3 => Ok(MessageIndex::SetSetting),
            6 => Ok(MessageIndex::Status),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ReceivedReportSetting {
    SerialNumer(SerialNumer),
    FirmwareVersion(FirmwareVersion),
    DeviceType(u16),
    Other,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct FirmwareVersion {
    #[doc = "Firmware version patch number"]
    pub firmware_patch: u8,
    #[doc = "Firmware version minor number"]
    pub firmware_minor: u8,
    #[doc = "Firmware version year"]
    pub firmware_year: u16,
}
