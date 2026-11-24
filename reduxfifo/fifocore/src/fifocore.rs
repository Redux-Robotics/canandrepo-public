use std::sync::Arc;

use parking_lot::{Mutex, MutexGuard};
use rustc_hash::FxHashMap;
use tokio::{sync::watch, task::JoinHandle};

use crate::BusId;
use crate::{
    ReadBuffer, ReduxFIFOMessage, ReduxFIFOSession, ReduxFIFOSessionConfig, Session, WriteBuffer,
    error::Error,
};

use crate::backends::{self, Backend, BackendOpenParams, MessageBackend, ReadBarrierCtx};

#[allow(unused)]
#[derive(Debug)]
struct DropAbortHandle(JoinHandle<()>);
impl Drop for DropAbortHandle {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The core of the FIFO event loop.
///
/// Be warned that its raw APIs are un-ergonomic for any programming language.
///
/// Including Rust, unfortunately.
#[derive(Debug)]
pub struct FIFOCore {
    /// we wrap this in a Mutex so that FIFOCore can be [`Sync`]
    buses: Mutex<FxHashMap<BusId, Box<dyn MessageBackend>>>,
    runtime: tokio::runtime::Handle,
    usb_evloop: Arc<Mutex<backends::usb::UsbEventLoop>>,
    #[allow(unused)]
    usb_hotplug: DropAbortHandle,
    loopback_buses: backends::loopback::LoopbackBusMatrix,
    loggers: Mutex<FxHashMap<BusId, crate::logger::Logger>>,
}

impl FIFOCore {
    /// create a new fifocore.
    pub fn new(runtime: tokio::runtime::Handle) -> Self {
        crate::timebase::init_program_epoch();
        let (usb_evloop, usb_hotplug) = {
            let usb_evloop = Arc::new(Mutex::new(backends::usb::UsbEventLoop::new()));
            let usb_hotplug = DropAbortHandle(runtime.spawn(backends::usb::UsbEventLoop::hotplug(
                Arc::downgrade(&usb_evloop),
            )));
            (usb_evloop, usb_hotplug)
        };

        let inst = Self {
            buses: Default::default(),
            runtime,
            usb_evloop,
            usb_hotplug,
            loopback_buses: Default::default(),
            loggers: Default::default(),
        };

        inst
    }

    /// gets the tokio runtime
    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
    }

    /// Searches for a bus matching the parameters.
    pub fn bus_matching_params(&self, params: &str) -> Option<BusId> {
        let buses = self.buses.lock();

        for ent in buses.values() {
            if ent.params_match(params) {
                return Some(ent.bus_id());
            }
        }
        None
    }

    /// Lists bus parameter strings that backends can currently discover.
    pub fn available_buses(&self) -> Vec<String> {
        let mut list = Vec::<String>::new();
        #[cfg(target_os = "linux")]
        list.extend(backends::socketcan::available_buses());
        list.sort_by(|s0: &String, s1: &String| {
            let Some((backend0, rest0)) = s0.split_once(':') else {
                return core::cmp::Ordering::Greater;
            };
            let Some((backend1, rest1)) = s1.split_once(':') else {
                return core::cmp::Ordering::Less;
            };
            let backend_cmp = backend0.cmp(backend1);
            if backend_cmp != core::cmp::Ordering::Equal {
                return backend_cmp;
            }
            // identical backends
            if matches!(backend0, "socketcan") {
                let bus_prefix0 = rest0.trim_end_matches(|c: char| c.is_ascii_digit());
                let bus_index0 = rest0
                    .split_at_checked(bus_prefix0.len())
                    .and_then(|(_, v)| v.parse::<u64>().ok())
                    .unwrap_or(0);
                let bus_prefix1 = rest1.trim_end_matches(|c: char| c.is_ascii_digit());
                let bus_index1 = rest1
                    .split_at_checked(bus_prefix1.len())
                    .and_then(|(_, v)| v.parse::<u64>().ok())
                    .unwrap_or(0);

                let bus_prefix_cmp = bus_prefix0.cmp(bus_prefix1);
                if bus_prefix_cmp != core::cmp::Ordering::Equal {
                    bus_prefix_cmp
                } else {
                    bus_index0.cmp(&bus_index1)
                }
            } else {
                rest0.cmp(rest1)
            }
        });
        list
    }

    /// Opens a new bus with the given parameters or returns an error..
    pub fn open_or_get_bus(&self, params: &str) -> Result<BusId, Error> {
        if let Some(id) = self.bus_matching_params(params) {
            return Ok(id);
        }
        self.open_bus(params)
    }

    fn dyn_open<B: Backend + 'static>(
        &self,
        next_id: BusId,
        params: &str,
        open: impl FnOnce(BackendOpenParams) -> Result<B, Error>,
    ) -> Result<Box<dyn MessageBackend>, Error> {
        Ok(Box::new(backends::BusController::new(
            next_id,
            params,
            self.runtime.clone(),
            open,
        )?))
    }

    /// Underlying open bus machinery.
    fn open_bus(&self, params: &str) -> Result<BusId, Error> {
        let mut buses = self.buses.lock();
        if buses.len() >= BusId::MAX as usize {
            return Err(Error::MaxBusesOpened);
        }
        let next_id = buses.keys().max().map_or(0, |v| *v + 1);

        let backend: Box<dyn MessageBackend> = if params.starts_with("socketcan") {
            cfg_select! {
                target_os = "linux" => {
                    self.dyn_open(next_id, params, backends::socketcan::SocketCanBackend::open)
                }
                _ => {
                    crate::log_error!("socketcan backend not supported on non-linux");
                    Err(Error::BusNotSupported)
                }
            }
        } else if params.starts_with("rdxusb") {
            let usb_evloop = self.usb_evloop.clone();
            self.dyn_open(next_id, params, move |p| {
                backends::rdxusb::RdxUsbBackend::open(p, usb_evloop)
            })
        } else if params.starts_with("ws:") {
            self.dyn_open(next_id, params, backends::websocket::WebSocketBackend::open)
        } else if params.starts_with("slcan:") {
            self.dyn_open(next_id, params, backends::slcan::SlcanBackend::open)
        } else if params.starts_with("lo:") {
            self.dyn_open(next_id, params, move |p| {
                backends::loopback::LoopBackend::open(p, &self.loopback_buses)
            })
        } else {
            crate::log_error!("Unknown bus backend {params}");
            Err(Error::InvalidBusParams)
        }?;
        buses.insert(next_id, backend);
        Ok(next_id)
    }

    /// Closes a bus if exists
    /// Accomplished by dropping the SessionController, which will in turn drop the Backend
    pub fn close_bus(&self, bus_id: BusId) -> Result<(), Error> {
        let mut buses = self.buses.lock();
        buses.remove(&bus_id).ok_or(Error::InvalidOrClosedBus)?;
        Ok(())
    }

    /// Describe a bus if it exists
    pub fn describe_bus(&self, bus_id: BusId) -> Option<String> {
        let buses = self.buses.lock();
        Some(buses.get(&bus_id)?.describe())
    }

    /// List of all buses
    pub fn buses(&self) -> Vec<BusId> {
        let buses = self.buses.lock();
        buses.keys().cloned().collect()
    }

    /// this is an Escape Hatch to let you do things in a locked fifocore context.
    ///
    /// Have fun!
    pub fn with_buses<'a, T>(
        &'a self,
        mut f: impl FnMut(MutexGuard<'a, FxHashMap<BusId, Box<dyn MessageBackend>>>) -> T,
    ) -> T {
        f(self.buses.lock())
    }

    /// Maximum packet size for this transport layer
    pub fn max_packet_size(&self, bus_id: BusId) -> Result<usize, Error> {
        let buses = self.buses.lock();
        buses
            .get(&bus_id)
            .ok_or(Error::InvalidOrClosedBus)
            .map(|b| b.max_packet_size())
    }

    /// list session for a bus id
    pub fn sessions(&self, bus_id: BusId) -> Vec<ReduxFIFOSession> {
        let buses = self.buses.lock();
        buses
            .get(&bus_id)
            .ok_or(Error::InvalidOrClosedBus)
            .map_or(Vec::new(), |b| b.sessions())
    }

    /// Opens a new session with the given initial read buffer.
    pub fn open_session(
        &self,
        bus_id: BusId,
        msg_count: usize,
        config: ReduxFIFOSessionConfig,
    ) -> Result<ReduxFIFOSession, Error> {
        let mut buses = self.buses.lock();
        let bus = buses.get_mut(&bus_id).ok_or(Error::InvalidOrClosedBus)?;
        bus.open_session(msg_count, config)
    }

    /// open managed session
    pub fn open_managed_session(
        self: &Arc<Self>,
        bus_id: BusId,
        msg_count: usize,
        config: ReduxFIFOSessionConfig,
    ) -> Result<Session, Error> {
        unsafe {
            Ok(Session::wrap(
                self.clone(),
                self.open_session(bus_id, msg_count, config)?,
            ))
        }
    }

    /// open a managed session by string
    pub fn open_managed_session_by_str(
        self: &Arc<Self>,
        bus_str: &str,
        msg_count: usize,
        config: ReduxFIFOSessionConfig,
    ) -> Result<Session, Error> {
        let bus_id = self.open_or_get_bus(bus_str)?;
        self.open_managed_session(bus_id, msg_count, config)
    }

    /// Closes a session.
    /// If the associated bus is already closed, return an error.
    pub fn close_session(&self, ses: ReduxFIFOSession) -> Result<ReadBuffer, Error> {
        let mut buses = self.buses.lock();
        let bus = buses
            .get_mut(&ses.bus_id())
            .ok_or(Error::InvalidOrClosedBus)?;
        bus.close_session(ses)
    }

    /// Executes a read barrier.
    /// This assumes all [`ReadBuffer`]s are passed in are associated with the same bus.
    ///
    /// Returns [`Error::InvalidBusParams`] if bus not present.
    pub fn read_barrier(
        &self,
        bus_id: BusId,
        rb: impl FnOnce(&mut ReadBarrierCtx<'_>),
    ) -> Result<(), Error> {
        let mut buses = self.buses.lock();
        let bus = buses.get_mut(&bus_id).ok_or(Error::InvalidOrClosedBus)?;
        let mut read_barrier = bus.read_barrier();
        rb(&mut read_barrier);
        read_barrier.finish();

        Ok(())
    }

    /// Shorthand for [`Self::read_barrier`] with a single buffer.
    pub fn read_barrier_single(&self, bus_id: BusId, buffer: &mut ReadBuffer) -> Result<(), Error> {
        self.read_barrier(bus_id, |ctx| ctx.swap(buffer))
    }

    /// Issue a read barrier for each `(bus_id, Iterator<Type = read_buffers>)` pair.
    /// Invalid buses will be skipped.
    pub fn read_barrier_for_each<'a, I>(&self, sessions: impl Iterator<Item = (BusId, I)>)
    where
        I: Iterator<Item = &'a mut ReadBuffer>,
    {
        let mut buses = self.buses.lock();
        for (bus_id, buffers) in sessions {
            if let Some(bus) = buses.get_mut(&bus_id) {
                bus.read_barrier().swap_all(buffers);
            }
        }
    }

    /// Executes a multi-bus read barrier.
    ///
    /// This locks all buses simultaneously before performing swaps.
    /// ## Performance
    /// uhhh your sessions closure should be good idk
    pub fn read_multi_barrier<I>(
        &self,
        input: &mut I,
        bus_to_lock: impl Fn(&I, BusId) -> bool,
        barrier_fn: impl Fn(&mut I, BusId, ReadBarrierCtx),
    ) {
        let mut buses = self.buses.lock();
        let mut queued_tasks = smallvec::SmallVec::<[(BusId, ReadBarrierCtx); 8]>::new();
        // lock all buses
        for (bus_id, bus) in buses.iter_mut() {
            if bus_to_lock(input, *bus_id) {
                queued_tasks.push((*bus_id, bus.read_barrier()));
            }
        }
        // perform swaps
        for (bus_id, rb) in queued_tasks {
            barrier_fn(input, bus_id, rb);
        }
    }

    /// Executes a write barrier.
    pub fn write_barrier<'a, A: core::ops::DerefMut<Target = WriteBuffer>>(
        &self,
        data: impl Iterator<Item = A>,
    ) {
        let mut buses = self.buses.lock();
        for mut buffer in data {
            let bus_id = buffer.meta.bus_id as BusId;
            buffer.ready_for_write();
            let Some(bus) = buses.get_mut(&bus_id) else {
                buffer.set_status(Err(Error::InvalidOrClosedBus));
                return;
            };
            bus.write_barrier(&mut buffer);
        }
    }

    /// Writes a single message.
    pub fn write_single(&self, msg: &ReduxFIFOMessage) -> Result<(), Error> {
        let mut buses = self.buses.lock();
        let bus = buses
            .get_mut(&msg.bus_id)
            .ok_or(Error::InvalidOrClosedBus)?;
        bus.write_single(msg)
    }

    /// Returns an RX buffer size listener.
    /// Return a [`watch::Receiver`] to wait on until ready.
    /// If the session is invalid, return [`Error`]
    pub fn rx_notifier(&self, ses: ReduxFIFOSession) -> Result<watch::Receiver<usize>, Error> {
        let mut buses = self.buses.lock();
        let bus = buses
            .get_mut(&ses.bus_id())
            .ok_or(Error::InvalidOrClosedBus)?;
        bus.rx_notifier(ses)
    }

    /// TODO: this is terrible.
    ///
    /// Needs:
    /// * auto-renaming
    /// * ability to hook multiple buses into one logger
    /// * wait why is this not a handle with an autodrop why are we just leaking this everywhere wtf
    pub fn open_log(&self, log_path: std::path::PathBuf, bus: BusId) -> Result<(), Error> {
        let time_sec = crate::timebase::now_ns() as f64 * 1e-9_f64;
        let actual_log_path = if log_path.is_dir() {
            if !log_path.exists() {
                crate::log_error!("Log file folder {} doesn't exist!!!", log_path.display());
                return Err(Error::Unknown);
            }
            let dt: chrono::DateTime<chrono::Utc> = std::time::SystemTime::now().into();

            let dt_fmt = dt.format("%Y_%M_%dT%H_%M_%S");
            log_path.join(format!("rdxlog_bus{bus}_{dt_fmt}_{time_sec:.06}.rdxlog"))
        } else {
            log_path
        };
        let mut buses = self.buses.lock();
        let bus_inst = buses.get_mut(&bus).ok_or(Error::InvalidOrClosedBus)?;
        let logger = crate::logger::Logger::new(actual_log_path, self.runtime().clone());
        bus_inst.set_logger(logger.sender());
        drop(buses);
        let mut loggers = self.loggers.lock();
        loggers.insert(bus, logger);

        Ok(())
    }

    /// Close the log
    pub fn close_log(&self, bus_id: BusId) -> Result<(), Error> {
        let mut loggers = self.loggers.lock();
        loggers.remove(&bus_id);
        drop(loggers);
        let mut buses = self.buses.lock();
        let bus_inst = buses.get_mut(&bus_id).ok_or(Error::InvalidOrClosedBus)?;
        bus_inst.set_logger(None);

        Ok(())
    }
}
