//! Socketcan backend
//!
//! ## Data model
//! This matches on two types of buses: socketcan:{bus-name} and socketcanfd:{bus-name}
//!
//! ## Opening a bus
//! When the bus is opened, a single TX write task for the corresponding bus is created.
//! A single RX read task is also opened.
//!
//! Sessions can be opened from this bus
//!
use core::sync::atomic::{AtomicBool, Ordering};
use std::{sync::Arc, time::Duration};

use parking_lot::Mutex;
use socketcan::{
    Frame, SocketOptions,
    id::{FdFlags, id_to_canid_t},
};

use crate::{
    MessageIdBuilder, ReduxFIFOMessage, ReduxFIFOSessionConfig, WriteBuffer,
    backends::{Backend, BackendOpenParams, SessionTable},
    error::Error,
    log_debug, log_error,
    timebase::now_ns,
};
use embedded_can::Frame as _;

fn socketcan_id(value: &ReduxFIFOMessage) -> socketcan::Id {
    unsafe {
        if value.short_id() {
            socketcan::Id::Standard(socketcan::StandardId::new_unchecked(
                (value.message_id & 0x7ff) as u16,
            ))
        } else {
            socketcan::Id::Extended(socketcan::ExtendedId::new_unchecked(
                value.message_id & 0x1fff_ffff,
            ))
        }
    }
}

impl TryFrom<&ReduxFIFOMessage> for socketcan::CanFrame {
    type Error = Error;
    fn try_from(value: &ReduxFIFOMessage) -> Result<Self, Error> {
        let data = value.data_slice();
        let id = socketcan_id(value);

        Ok(if value.err() {
            Self::Error(
                socketcan::CanErrorFrame::new_error(id_to_canid_t(id), data)
                    .map_err(|_| Error::DataTooLong)?,
            )
        } else if value.rtr() {
            Self::Remote(
                socketcan::CanRemoteFrame::new_remote(id, value.data_size as usize)
                    .ok_or(Error::DataTooLong)?,
            )
        } else {
            Self::Data(socketcan::CanDataFrame::new(id, data).ok_or(Error::DataTooLong)?)
        })
    }
}

impl TryFrom<&ReduxFIFOMessage> for socketcan::CanAnyFrame {
    type Error = Error;
    fn try_from(value: &ReduxFIFOMessage) -> Result<Self, Error> {
        let data = value.data_slice();

        if value.no_fd() {
            return Ok(socketcan::CanFrame::try_from(value)?.into());
        }
        let id = socketcan_id(value);
        Ok(if value.err() {
            Self::Error(
                socketcan::CanErrorFrame::new_error(id_to_canid_t(id), data)
                    .map_err(|_| Error::DataTooLong)?,
            )
        } else if value.rtr() {
            Self::Remote(
                socketcan::CanRemoteFrame::new_remote(id, value.data_size as usize)
                    .ok_or(Error::DataTooLong)?,
            )
        } else {
            let mut flags = FdFlags::empty();
            flags.set(FdFlags::FDF, !value.no_fd());
            flags.set(FdFlags::BRS, !value.no_brs());

            Self::Fd(socketcan::CanFdFrame::with_flags(id, data, flags).ok_or(Error::DataTooLong)?)
        })
    }
}

#[derive(Debug)]
enum CanBus {
    /// CAN 2.0b-configured socket
    Can2(socketcan::tokio::CanSocket),
    /// CAN FD-configured socket
    CanFd(socketcan::tokio::CanFdSocket),
}

impl CanBus {
    fn is_canfd(bus: &str) -> bool {
        // the MTU is either 16 (can 2.0) or 72 (can fd)
        let Ok(mtu_data) =
            std::fs::read(std::path::Path::new("/sys/class/net").join(bus).join("mtu"))
        else {
            return false;
        };
        mtu_data == b"72\n"
    }

    pub fn open(bus: &str) -> Result<CanBus, Error> {
        let open_fail = |e| {
            log_error!("Failed to open socketcan iface `{bus}`: {e}");
            Error::FailedToOpenBus
        };
        let addr = socketcan::CanAddr::from_iface(bus).map_err(|e| {
            log_error!("Failed to acquire socketcan iface `{bus}`: {e}");
            Error::FailedToOpenBus
        })?;

        if Self::is_canfd(bus) {
            let bus = socketcan::tokio::CanFdSocket::open_addr(&addr).map_err(open_fail)?;
            bus.set_loopback(false).map_err(open_fail)?;
            Ok(Self::CanFd(bus))
        } else {
            let bus = socketcan::tokio::CanSocket::open_addr(&addr).map_err(open_fail)?;
            bus.set_loopback(false).map_err(open_fail)?;
            Ok(Self::Can2(bus))
        }
    }

    pub fn is_fd(&self) -> bool {
        match self {
            CanBus::Can2(_) => false,
            CanBus::CanFd(_) => true,
        }
    }

    async fn read_frame(&self) -> Result<(socketcan::frame::CanAnyFrame, i64), std::io::Error> {
        match self {
            CanBus::Can2(sock) => sock
                .read_frame()
                .await
                .map(|frame| (frame.into(), now_ns())),
            CanBus::CanFd(sock) => sock.read_frame().await.map(|frame| (frame, now_ns())),
        }
    }

    pub async fn recv_msg(
        &self,
        state: &SocketCanBackendState,
    ) -> Result<ReduxFIFOMessage, std::io::Error> {
        let (frame, ts) = loop {
            break match tokio::time::timeout(Duration::from_millis(500), self.read_frame()).await {
                Ok(Ok(msg)) => msg,
                Ok(Err(e)) => {
                    return Err(e);
                }
                Err(_) => {
                    // We enforce this timeout to check if the device still exists.
                    // This is because we can't naturally figure out if the bus is actually gone.
                    let _ = socketcan::CanAddr::from_iface(&state.bus_str)
                        .map_err(|_| std::io::Error::from(std::io::ErrorKind::NetworkDown))?;
                    continue;
                }
            };
        };

        let mut data = [0u8; 64];
        let frame_data = frame.data();
        data[..frame_data.len()].copy_from_slice(frame_data);
        let timestamp = ts as u64;

        let mut flags = 0;
        if self.is_fd() {
            if matches!(frame, socketcan::CanAnyFrame::Normal(..)) {
                flags |= ReduxFIFOMessage::FLAG_NO_FD;
            }
            if let socketcan::CanAnyFrame::Fd(fd_frame) = frame
                && !fd_frame.is_brs()
            {
                flags |= ReduxFIFOMessage::FLAG_NO_BRS;
            }
        }

        Ok(ReduxFIFOMessage {
            message_id: MessageIdBuilder::new(frame.id_word())
                .err(frame.is_error_frame())
                .rtr(frame.is_remote_frame())
                .short_id(!frame.is_extended())
                .build(),
            bus_id: state.bus_id,
            flags,
            data_size: frame.dlc() as u8,
            timestamp,
            data,
        })
    }

    pub fn write(&self, frame: &ReduxFIFOMessage) -> Result<(), Error> {
        match self {
            Self::Can2(bus) => bus.try_write_frame(frame.try_into()?),
            Self::CanFd(bus) => {
                let fd_frame: socketcan::CanAnyFrame = frame.try_into()?;
                bus.try_write_frame(&fd_frame)
            }
        }
        .map_err(|e| {
            if e.raw_os_error() == Some(105) || e.kind() == std::io::ErrorKind::WouldBlock {
                // 105 => "No buffer space available"
                Error::BusBufferFull
            } else {
                log_error!("Failed to write packet to socketcan: {e}");
                Error::BusWriteFail
            }
        })
    }

    async fn reopen_bus(state: &SocketCanBackendState) -> Self {
        loop {
            log_debug!("Attempting to open SocketCAN bus `{}`", state.bus_str);
            let Ok(new_bus) = Self::open(&state.bus_str) else {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            log_debug!("SocketCAN bus {} opened!", state.bus_str);
            break new_bus;
        }
    }
}

#[derive(Debug, Clone)]
struct SocketCanBackendState {
    bus_str: String,
    bus_id: u16,
    fd: Arc<AtomicBool>,
}

async fn socketcan_read_loop(
    state: SocketCanBackendState,
    write_bus: Arc<Mutex<Option<Arc<CanBus>>>>,
    ses_table: Arc<Mutex<SessionTable>>,
) {
    log_debug!("Opened SocketCAN bus `{}`", state.bus_str);
    let maybe_bus = write_bus.lock().clone();
    let mut bus = match maybe_bus {
        Some(bus) => bus,
        None => {
            let new_bus = Arc::new(CanBus::reopen_bus(&state).await);
            state.fd.store(new_bus.is_fd(), Ordering::Release);
            write_bus.lock().replace(new_bus.clone());
            new_bus
        }
    };

    loop {
        let msg = match bus.recv_msg(&state).await {
            Ok(msg) => msg,
            Err(e) => {
                log_error!(
                    "Failed to read msg: {e}; attempting to open SocketCAN bus `{}`",
                    state.bus_str
                );
                // invalidate the old bus
                write_bus.lock().take();
                bus = Arc::new(CanBus::reopen_bus(&state).await);
                // insert new bus
                write_bus.lock().replace(bus.clone());
                continue;
            }
        };

        ses_table.lock().ingest_message(msg);
    }
}

/// SocketCAN backend.
#[derive(Debug)]
pub struct SocketCanBackend {
    /// we need this for the write path
    state: SocketCanBackendState,
    /// read loop task
    read_task: tokio::task::JoinHandle<()>,
    /// Be not afraid. This (unfortunately) exists for good reason.
    ///
    /// * the inner `Arc<CanBus>` exists so the read loop can hold a `CanBus` alias without locking.
    ///   It clones the `Arc` to shove into this variable for the sake of the write path.
    /// * the `Option` is `None` if the bus is invalid/not open yet
    /// * the outer `Arc` exists for data sharing with the read loop.
    write_bus: Arc<Mutex<Option<Arc<CanBus>>>>,
}

impl SocketCanBackend {
    /// Opener
    pub fn open(
        BackendOpenParams {
            bus_id,
            params,
            runtime,
            ses_table,
        }: BackendOpenParams<'_>,
    ) -> Result<Self, Error> {
        log_debug!("open socketcan: {bus_id}");
        let is_fd = Arc::new(AtomicBool::new(false));
        let state = match params.split_once(":") {
            Some(("socketcan", bus)) => SocketCanBackendState {
                bus_str: bus.to_string(),
                bus_id,
                fd: is_fd.clone(),
            },
            Some((invalid_0, invalid_1)) => {
                log_error!("Invalid SocketCAN bus string {invalid_0}:{invalid_1}.");
                log_error!("Expected `socketcan:{{bus name here}}");
                return Err(Error::BusNotSupported);
            }
            None => {
                return Err(Error::BusNotSupported);
            }
        };

        let write_bus = if tokio::runtime::Handle::try_current().is_ok() {
            // if we're in a tokio runtime, open it directly to avoid double-block
            CanBus::open(&state.bus_str)
                .map(|cb| {
                    state.fd.store(cb.is_fd(), Ordering::Release);
                    Arc::new(cb)
                })
                .ok()
        } else {
            // if we're not, have the tokio runtime do it
            runtime
                .block_on((async || CanBus::open(&state.bus_str))())
                .ok()
                .map(Arc::new)
        };
        let write_bus = Arc::new(Mutex::new(write_bus));

        let read_task = runtime.spawn(socketcan_read_loop(
            state.clone(),
            write_bus.clone(),
            ses_table,
        ));

        Ok(Self {
            state,
            read_task,
            write_bus,
        })
    }
}

impl Backend for SocketCanBackend {
    fn params_match(&self, params: &str) -> bool {
        matches!(params.split_once(":"), Some(("socketcan", bus)) if bus == self.state.bus_str)
    }

    fn start_session(
        &mut self,
        _msg_count: usize,
        _config: &ReduxFIFOSessionConfig,
    ) -> Result<(), crate::error::Error> {
        Ok(())
    }

    fn write_messages(&mut self, messages: &mut WriteBuffer) {
        let mut status = Ok(());
        let mut written = 0_usize;
        let write_bus = self.write_bus.lock();
        if let Some(bus) = write_bus.as_ref() {
            for msg in messages.messages() {
                match bus.write(msg) {
                    Ok(_) => {
                        written += 1;
                    }
                    Err(e) => {
                        status = Err(e);
                        break;
                    }
                }
            }
        } else {
            status = Err(Error::BusWriteFail);
        };

        messages.meta.messages_written = written;
        messages.set_status(status);
    }

    fn write_single(&mut self, msg: &ReduxFIFOMessage) -> Result<(), Error> {
        self.write_bus
            .lock()
            .as_ref()
            .ok_or(Error::BusWriteFail)?
            .write(msg)
    }

    fn max_packet_size(&self) -> usize {
        if self.state.fd.load(Ordering::Acquire) {
            64
        } else {
            8
        }
    }

    fn describe(&self) -> String {
        format!("socketcan:{}", self.state.bus_str)
    }
}

impl Drop for SocketCanBackend {
    fn drop(&mut self) {
        self.read_task.abort();
    }
}

/// Lists every SocketCAN bus-string interface present on the system.
pub fn available_buses() -> Vec<String> {
    // go find the right ARPHRD type in /sys/class/net
    const ARPHRD_CAN: &str = "280";
    const SYS_CLASS_NET: &str = "/sys/class/net";

    let Ok(entries) = std::fs::read_dir(SYS_CLASS_NET) else {
        return Vec::new();
    };

    entries
        .flatten()
        .filter(|entry| {
            std::fs::read_to_string(entry.path().join("type"))
                .is_ok_and(|kind| kind.trim() == ARPHRD_CAN)
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .map(|interface| format!("socketcan:{interface}"))
        .collect()
}
