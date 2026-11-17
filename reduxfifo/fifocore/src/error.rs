use core::fmt;

use num_enum::{IntoPrimitive, TryFromPrimitive};

macro_rules! defn_error {
    ($(($name:ident, $cname:ident, $int_repr:literal, $http_code:literal, $msg:literal),)+) => {
        $(
            #[doc = $msg]
            pub const $cname: i32 = $int_repr;
        )+

        #[doc = "ReduxFIFO errors"]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, TryFromPrimitive, IntoPrimitive, serde::Serialize, serde::Deserialize)]
        #[repr(i32)]
        pub enum Error {
            $(
                #[doc = $msg]
                $name = $cname,
            )+
        }

        impl Error {
            /// static rust-string
            #[must_use]
            pub const fn message(self) -> &'static str {
                match self {
                    $(
                        Self::$name => $msg,
                    )+
                }
            }

            /// static null-terminated string
            #[must_use]
            pub const fn cstr_message(self) -> &'static core::ffi::CStr {
                match self {
                    $(
                        Self::$name => cstr_literal::cstr!($msg),
                    )+
                }
            }

            /// http code
            #[must_use]
            pub const fn http_code(self) -> u16 {
                match self {
                    $(
                        Self::$name => $http_code,
                    )+
                }
            }
        }

    };
}

#[rustfmt::skip]
defn_error!(
    // 000: you passed in bad data at the calling convention
    (Unknown,               REDUXFIFO_UNKNOWN,                 -1, 500, "Unknown"),
    (NotInitialized,        REDUXFIFO_NOT_INITIALIZED,         -2, 503, "ReduxFIFO not initialized"),
    (NullArgument,          REDUXFIFO_NULL_POINTER_ARGUMENT,   -3, 400, "Null pointer passed as argument"),
    (JavaInvalidByteBuffer, REDUXFIFO_JAVA_INVALID_BYTEBUFFER, -4, 400, "Invalid ByteBuffer passed"),

    // 100: bus operations
    (InvalidBusParams,   REDUXFIFO_INVALID_BUS_PARAMS,    -100, 400, "Invalid bus parameter string"),
    (BusAlreadyOpened,   REDUXFIFO_BUS_ALREADY_OPENED,    -101, 400, "Bus has already been opened"),
    (MaxBusesOpened,     REDUXFIFO_MAX_BUSES_OPENED,      -102, 500, "No more bus IDs can be allocated"),
    (BusNotSupported,    REDUXFIFO_BUS_NOT_SUPPORTED,     -103, 500, "Bus not supported on this platform"),
    (InvalidOrClosedBus, REDUXFIFO_INVALID_OR_CLOSED_BUS, -104, 400, "Invalid or closed bus index"),
    (FailedToOpenBus,    REDUXFIFO_FAILED_TO_OPEN_BUS,    -105, 500, "Failed to open bus"),
    (BusReadFail,        REDUXFIFO_BUS_READ_FAIL,         -106, 500, "Failed to read bus"),
    (BusWriteFail,       REDUXFIFO_BUS_WRITE_FAIL,        -107, 500, "Failed to write message to bus"),
    (BusBufferFull,      REDUXFIFO_BUS_BUFFER_FULL,       -108, 503, "Bus write buffer is full; retry later"),
    (BusDeviceBusy,      REDUXFIFO_BUS_DEVICE_BUSY,       -109, 400, "Bus device is claimed by another backend (e.g. another USB backend)."),

    // 200: session operations
    (InvalidSessionID,         REDUXFIFO_INVALID_SESSION_ID,          -200, 400, "Invalid session ID"),
    (SessionAlreadyOpened,     REDUXFIFO_SESSION_ALREADY_OPENED,      -201, 400, "Session ID already opened"),
    (MaxSessionsOpened,        REDUXFIFO_MAX_SESSIONS_OPENED,         -202, 500, "Maximum number of sessions opened"),
    (SessionClosed,            REDUXFIFO_SESSION_CLOSED,              -203, 400, "Session closed during operation"),
    (MessageReceiveTimeout,    REDUXFIFO_MESSAGE_RECEIVE_TIMEOUT,     -204, 500, "Message receive timeout"),
    (InvalidSessionBufferSize, REDUXFIFO_INVALID_SESSION_BUFFER_SIZE, -205, 400, "Invalid session buffer size (not greater than 0)"),

    // 300: backend-specific errors
    (HalCanOpenSessionFail,  REDUXFIFO_HAL_CAN_OPEN_SESSION_FAIL, -301, 500, "HAL_CAN_OpenStreamSession() failed"),
    (UsbClosed,              REDUXFIFO_USB_CLOSED,                -302, 500, "USB transport has closed"),

    // 400: backend-general errors
    (DataTooLong,            REDUXFIFO_DATA_TOO_LONG,             -400, 400, "Data length too long for this transport backend"),
);

impl Error {
    /// convert from a known error code
    pub fn err_code(code: i32) -> Self {
        Self::try_from(code).unwrap_or(Self::Unknown)
    }

    /// convert from an i32 code
    pub fn from_code(code: i32) -> Result<(), Self> {
        if code == REDUXFIFO_OK {
            Ok(())
        } else {
            Err(Self::err_code(code))
        }
    }
}

/// no error
pub const REDUXFIFO_OK: i32 = 0;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "ReduxFIFO Error: {}", self.message())
    }
}

impl core::error::Error for Error {}
