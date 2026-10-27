//! FRC/FTC CAN ID helpers.
//!
//! For more information, see
//! [the official documentation.](https://docs.wpilib.org/en/stable/docs/software/can-devices/can-addressing.html)
#![no_std]
#![warn(missing_docs)]
use num_enum::{FromPrimitive, IntoPrimitive};

/// Generic filter for a device id, with 1s as matching.
pub const DEVICE_FILTER: FirstCanId = FirstCanId::new(0x1fff_003f);
/// Global disable actuators packet id.
pub const GLOBAL_DISABLE: FirstCanId = FirstCanId::new(0);
/// System reset id.
pub const SYSTEM_RESET: FirstCanId = FirstCanId::new(1);
/// System resume id.
pub const SYSTEM_RESUME: FirstCanId = FirstCanId::new(10);

/// Newtype for an FIRST-CAN ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct FirstCanId(u32);
impl FirstCanId {
    /// Build an ID from constituent parts.
    ///
    /// No checks are done to ensure that `api_index <= 1023` and `device_number <= 63`;
    /// they will be masked if they are too large.
    pub const fn build(
        device_type: DeviceType,
        manufacturer: Manufacturer,
        api_idx: u16,
        device_number: u8,
    ) -> Self {
        Self(0)
            .with_device_type(device_type)
            .with_manufacturer(manufacturer)
            .with_api_index(api_idx)
            .with_device_number(device_number)
    }

    /// Instantiates a new id from a raw 29-bit id.
    /// The top three bits are preserved.
    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    /// Gets the device number (0..=63).
    ///
    /// Note that not all valid device numbers necessarily correspond to a device;
    /// some vendors specifically set aside 0 and/or 63 as "broadcast" or "unprogrammed".
    pub const fn device_number(self) -> u8 {
        (self.0 & 0x3f) as u8
    }

    /// Return instance with a different device number.
    ///
    /// Device numbers should be between 0..=63.
    /// Only the lower 6 bits of `n` are kept.
    pub const fn with_device_number(self, device_number: u8) -> Self {
        Self((self.0 & !0x3f) | (device_number as u32 & 0x3f))
    }

    /// Gets the API index (0..=1024)
    pub const fn api_index(self) -> u16 {
        ((self.0 >> 6) & 0x3ff) as u16
    }

    /// Return an instance with a different API index
    pub const fn with_api_index(self, api_index: u16) -> Self {
        Self((self.0 & !(0x3ff << 6)) | ((api_index as u32 & 0x3ff) << 6))
    }

    /// Gets the manufacturer as an enum.
    pub const fn manufacturer(self) -> Manufacturer {
        Manufacturer::from_u8(((self.0 >> 16) & 0xff) as u8)
    }

    /// Return an instance with a different manufacturer
    pub const fn with_manufacturer(self, manufacturer: Manufacturer) -> Self {
        Self((self.0 & !(0xff << 16)) | ((manufacturer.as_u8() as u32) << 16))
    }

    /// Gets the device type.
    pub const fn device_type(self) -> DeviceType {
        DeviceType::from_u8(((self.0 >> 24) & 0x1f) as u8)
    }

    /// Return an instance with a different device type
    pub const fn with_device_type(self, device_type: DeviceType) -> Self {
        Self((self.0 & !(0x1f << 24)) | ((device_type.as_u8() as u32) << 24))
    }

    /// Return the raw value.
    pub const fn as_u32(self) -> u32 {
        self.0
    }
}

impl From<u32> for FirstCanId {
    fn from(value: u32) -> Self {
        Self(value)
    }
}

impl From<FirstCanId> for u32 {
    fn from(value: FirstCanId) -> Self {
        value.0
    }
}

/// Newtype for a robot controller CAN heartbeat.
///
/// If this packet is not seen for ~100 milliseconds, or [`Self::system_watchdog`] returns false,
/// then the robot's actuators are expected to be disabled.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Heartbeat(u64);

impl Heartbeat {
    /// ID of the CAN heartbeat.
    pub const ID: FirstCanId = FirstCanId::new(0x01011840);

    /// Instantiates from an array.
    pub const fn new(data: [u8; 8]) -> Self {
        Self(u64::from_be_bytes(data))
    }

    /// Raw data bytes.
    pub const fn data(&self) -> [u8; 8] {
        self.0.to_be_bytes()
    }

    /// Match time in seconds
    pub const fn match_time_seconds(&self) -> u8 {
        // u8
        self.0 as u8
    }

    /// Match number
    pub const fn match_number(&self) -> u16 {
        // u10
        ((self.0 >> 8) & 0x3ff) as u16
    }

    /// Replay number
    pub const fn replay_number(&self) -> u8 {
        // u5
        ((self.0 >> 18) & 0x1f) as u8
    }

    /// FTC Motor Override.
    ///
    /// This is true when a hardware client is allowing the enablement of FTC motors without a DS.
    pub const fn ftc_motor_override(&self) -> bool {
        (self.0 & (1 << 23)) != 0
    }

    /// True if on the red alliance
    pub const fn red_alliance(&self) -> bool {
        (self.0 & (1 << 24)) != 0
    }

    /// True if the robot is enabled.
    pub const fn enabled(&self) -> bool {
        (self.0 & (1 << 25)) != 0
    }

    /// True if it is currently autonomous.
    pub const fn autonomous(&self) -> bool {
        (self.0 & (1 << 26)) != 0
    }

    /// True if the DS indicates test mode.
    pub const fn test_mode(&self) -> bool {
        (self.0 & (1 << 27)) != 0
    }

    /// True if motors can be energized.
    ///
    /// THIS IS THE ONLY FLAG THAT MATTERS FOR MOTOR SAFETY.
    pub const fn system_watchdog(&self) -> bool {
        (self.0 & (1 << 28)) != 0
    }

    /// Tournament type
    pub const fn tournament_type(&self) -> u8 {
        // u3
        ((self.0 >> 29) & 0b111) as u8
    }

    /// Time of day (year)
    pub const fn time_of_day_year(&self) -> u8 {
        // u6
        ((self.0 >> 32) & 0x3f) as u8
    }

    /// Time of day (month)
    pub const fn time_of_day_month(&self) -> u8 {
        // u4
        ((self.0 >> 38) & 0xf) as u8
    }

    /// Time of day (day)
    pub const fn time_of_day_day(&self) -> u8 {
        // u5
        ((self.0 >> 42) & 0x1f) as u8
    }

    /// Time of day (seconds)
    pub const fn time_of_day_sec(&self) -> u8 {
        // u6
        ((self.0 >> 47) & 0x3f) as u8
    }

    /// Time of day (minutes)
    pub const fn time_of_day_min(&self) -> u8 {
        // u6
        ((self.0 >> 53) & 0x3f) as u8
    }

    /// Time of day (hours)
    pub const fn time_of_day_hour(&self) -> u8 {
        // u5
        ((self.0 >> 59) & 0x1f) as u8
    }
}

impl core::fmt::Debug for Heartbeat {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CanHeartbeat")
            .field("data", &self.data())
            .field("match_time_seconds", &self.match_time_seconds())
            .field("match_number", &self.match_number())
            .field("replay_number", &self.replay_number())
            .field("ftc_motor_override", &self.ftc_motor_override())
            .field("red_alliance", &self.red_alliance())
            .field("enabled", &self.enabled())
            .field("autonomous", &self.autonomous())
            .field("test_mode", &self.test_mode())
            .field("system_watchdog", &self.system_watchdog())
            .field("tournament_type", &self.tournament_type())
            .field("time_of_day_year", &self.time_of_day_year())
            .field("time_of_day_month", &self.time_of_day_month())
            .field("time_of_day_day", &self.time_of_day_day())
            .field("time_of_day_sec", &self.time_of_day_sec())
            .field("time_of_day_min", &self.time_of_day_min())
            .field("time_of_day_hour", &self.time_of_day_hour())
            .finish()
    }
}

macro_rules! defn_enum {
    (
        $(
            #[doc = $top_doc:literal]
        )*
        pub enum $enum_name:ident $(<$bits:literal>)? {
            $(
                $(#[doc = $doc:literal])*
                $name:ident = $value:literal,
            )+

            #[num_enum(catch_all)]
            $(#[doc = $catch_all_doc:literal])*
            $catch_all_name:ident(u8),
        }
    ) => {

        $(#[doc = $top_doc])*
        #[derive(
            Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, FromPrimitive, IntoPrimitive, Hash,
        )]
        #[non_exhaustive]
        #[repr(u8)]
        pub enum $enum_name {
            $(
                $(#[doc = $doc])*
                $name = $value,
            )+
            $(#[doc = $catch_all_doc])*
            #[num_enum(catch_all)]
            $catch_all_name(u8),
        }


        impl $enum_name {
            /// Const-conversion to a u8
            pub const fn as_u8(self) -> u8 {
                match self {
                    $(Self::$name => $value,)+
                    Self::$catch_all_name(value) => value,
                }
            }

            /// Const-conversion from a u8.
            /// Excess MSBs will be discarded.
            pub const fn from_u8(value: u8) -> Self {
                match value $(& ((1 << $bits) - 1))? {
                    $($value => Self::$name,)+
                    other => Self::$catch_all_name(other)
                }
            }
        }
    };
}

defn_enum!(
    /// CAN device types.
    ///
    /// These compose the 5 top-most bits of the CAN id.
    pub enum DeviceType<5> {
        /// Broadcast type; not device specific
        Broadcast = 0,
        /// Robot controller
        RobotController = 1,
        /// Motor controller
        MotorController = 2,
        /// Relay controller
        RelayController = 3,
        /// Gyro sensor
        GyroSensor = 4,
        /// Accelerometer
        Accelerometer = 5,
        /// Distance sensor.
        ///
        /// (Formerly "ultrasonic sensor")
        DistanceSensor = 6,
        /// Encoder (formerly "gear tooth sensor")
        Encoder = 7,
        /// Power distribution module (e.g. PDP/H)
        PowerDistributionModule = 8,
        /// Pneumatics controller
        PneumaticsController = 9,
        /// Miscellaneous
        Miscellaneous = 10,
        /// IO breakout
        IOBreakout = 11,
        /// Servo controller
        ServoController = 12,
        /// Color sensor
        ColorSensor = 13,
        /// Firmware update
        FirmwareUpdate = 31,
        #[num_enum(catch_all)]
        /// Everything else
        Reserved(u8),
    }
);

defn_enum!(
    /// Non-exhaustive list of CAN device vendors.
    pub enum Manufacturer {
        /// Global broadcast (e.g. for global disable)
        Broadcast = 0,
        /// National Instruments
        Ni = 1,
        /// Limelight
        ///
        /// (Previously Luminary Micro; e.g. for CAN Jaguars.)
        Limelight = 2,
        /// FIRST
        ///
        /// (Previously DEKA)
        First = 3,
        /// Cross the Road Electronics
        Ctre = 4,
        /// Rev Robotics
        Rev = 5,
        /// Grapple
        Grapple = 6,
        /// MindSensors
        MindSensors = 7,
        /// Reserved for team use custom electronics
        TeamUse = 8,
        /// Kauai Labs
        Kauai = 9,
        /// Copperforge
        Copperforge = 10,
        /// Playing with Fusion
        PlayingWithFusion = 11,
        /// Studica
        Studica = 12,
        /// The Thrifty Bot
        Thrifty = 13,
        /// Redux Robotics
        Redux = 14,
        /// AndyMark
        AndyMark = 15,
        /// Vivid Hosting
        Vivid = 16,
        /// Vertos Robotics
        Vertos = 17,
        /// SWYFT Robotics
        Swyft = 18,
        /// Lumyn Labs
        Lumyn = 19,
        /// Brushland Labs
        Brushland = 20,
        #[num_enum(catch_all)]
        /// Other vendor code
        Unknown(u8),
    }
);

#[test]
fn test_hb_watchdog() {
    let hb_raw_disabled = [0xb8, 0x4e, 0x0e, 0xbc, 0x00, 0x00, 0x00, 0xff];
    let hb = Heartbeat::new(hb_raw_disabled);
    assert!(!hb.system_watchdog());
    let hb_raw_enabled = [0x39, 0xc7, 0x0e, 0x7d, 0x13, 0x00, 0x00, 0xff];
    let hb = Heartbeat::new(hb_raw_enabled);
    assert!(hb.system_watchdog());
    let hb_raw_no_watchdog = [0x39, 0xd7, 0x0e, 0x7d, 0x02, 0x00, 0x00, 0xff];
    let hb = Heartbeat::new(hb_raw_no_watchdog);
    assert!(!hb.system_watchdog());
}

#[test]
fn test_ids() {
    assert_eq!(
        Heartbeat::ID,
        FirstCanId::build(DeviceType::RobotController, Manufacturer::Ni, 0x061, 0)
    );
}
