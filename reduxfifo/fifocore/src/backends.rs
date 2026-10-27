#[cfg(target_os = "linux")]
pub mod socketcan;

/// loopback
pub mod loopback;
/// rdxusb
pub mod rdxusb;
/// slcan
pub mod slcan;
/// usb shared
pub mod usb;
/// websocket
pub mod websocket;

use std::sync::Arc;

use rustc_hash::FxHashMap;
use tokio::sync::watch;

use crate::{
    BusId, ReadBuffer, ReduxFIFOMessage, ReduxFIFOSession, ReduxFIFOSessionConfig, WriteBuffer,
    error::Error, logger::LoggerTx,
};

/// monomorphizing trait for `Box<dyn MessageBackend>`
pub trait MessageBackend: Send + core::fmt::Debug {
    /// Open a new [`ReduxFIFOSession`] with this backend.
    fn open_session(
        &mut self,
        msg_count: usize,
        config: ReduxFIFOSessionConfig,
    ) -> Result<ReduxFIFOSession, Error>;
    /// Closes a given [`ReduxFIFOSession`] by its session ID.
    /// This also returns the currently held read buffer
    fn close_session(&mut self, ses: ReduxFIFOSession) -> Result<ReadBuffer, Error>;
    /// Executes a read barrier.
    ///
    /// This returns an accessor context struct that holds a lock on the internal session table lock,
    /// which pauses any further updates until dropped.
    ///
    /// After swapping all buffers using the context, the lock is released and the read barrier is considered complete.
    ///
    /// Control of the previously used [`ReadBuffer`]s is handed back to the API caller.
    fn read_barrier<'a>(&'a mut self) -> ReadBarrierCtx<'a>;
    /// Executes a write barrier.
    /// Backends are generally expected to complete the operation without blocking.
    /// If they block, they will tell you that they are at capacity for back-pressure reasons.
    ///
    /// The backend does not own the underlying buffers.
    fn write_barrier(&mut self, data: &mut WriteBuffer);
    /// Checks if the bus address parameters match this message backend.
    fn params_match(&self, params: &str) -> bool;
    /// Get an RX size notifier for a session.
    fn rx_notifier(&mut self, ses: ReduxFIFOSession) -> Result<watch::Receiver<usize>, Error>;

    /// Write a single message.
    fn write_single(&mut self, msg: &ReduxFIFOMessage) -> Result<(), Error>;

    /// list of sessions
    fn sessions(&self) -> Vec<ReduxFIFOSession>;
    /// bus id
    fn bus_id(&self) -> BusId;
    /// initializing parameters
    fn params<'a>(&'a self) -> &'a str;
    /// id cache
    fn id_cache(&self) -> IdCache;
    /// supported packet size for backend (variable, instance dependent)
    fn max_packet_size(&self) -> usize;
    /// logger
    fn set_logger(&mut self, logger: LoggerTx);
    /// Describe the bus; typically an alias for [`Backend::describe`]
    fn describe(&self) -> String;
}

/// this is what `backends/*.rs` actually implements
pub trait Backend: core::fmt::Debug + Send {
    /// Start the session.
    /// Enclosed is also an arc/mutex state map, that the backend is responsible for
    /// inserting a [`SessionState`] into
    fn start_session(
        &mut self,
        msg_count: usize,
        config: &ReduxFIFOSessionConfig,
    ) -> Result<(), Error>;

    /// Write multiple messages onto bus
    ///
    /// If not defined, will fallback to impl with [`Backend::write_single`].
    /// Not all backends may have an efficient write-multiple primitive, after all.
    fn write_messages(&mut self, messages: &mut WriteBuffer) {
        let mut status = Ok(());
        let mut written = 0_usize;
        for msg in messages.messages() {
            match self.write_single(msg) {
                Ok(_) => {
                    written += 1;
                }
                Err(e) => {
                    status = Err(e);
                    break;
                }
            }
        }
        messages.meta.messages_written = written;
        messages.set_status(status);
    }
    /// Write single message onto the bus, return Ok on success
    fn write_single(&mut self, msg: &ReduxFIFOMessage) -> Result<(), Error>;
    /// Checks if the bus address parameters match this message backend.
    fn params_match(&self, params: &str) -> bool;
    /// The maximum packet size for this message backend.
    fn max_packet_size(&self) -> usize;
    /// Describe the backend in a user-readable form.
    fn describe(&self) -> String;
}

/// id cache
#[derive(Debug, Clone, Default)]
pub struct IdCache(pub FxHashMap<u32, u64>);
impl IdCache {
    /// update with new message. erase all operation IDs
    pub fn update(&mut self, id: u32, ts: u64) {
        let message_key = id & first_can_id::DEVICE_FILTER.as_u32();
        if let Some(ent) = self.0.get_mut(&message_key) {
            *ent = ts;
        } else {
            self.0.insert(message_key, ts);
        }
    }
}

/// global session table
#[derive(Debug)]
pub struct SessionTable {
    sessions: FxHashMap<ReduxFIFOSession, SessionState>,
    id_cache: IdCache,
    bus_id: u16,
    logger: LoggerTx,
}
impl SessionTable {
    /// ingest a message
    pub fn ingest_message(&mut self, msg: ReduxFIFOMessage) {
        self.id_cache.update(msg.message_id, msg.timestamp);
        for ses in self
            .sessions
            .values_mut()
            .filter(|ses| ses.config.message_matches(&msg))
        {
            ses.read_buf.add_message(msg);
            ses.update_rx_notifier();
        }
        if let Some(logger) = &mut self.logger {
            logger.try_send(msg).ok();
        }
    }

    /// instaniateor
    pub fn new(bus_id: u16) -> Self {
        Self {
            sessions: Default::default(),
            id_cache: Default::default(),
            bus_id,
            logger: None,
        }
    }
}

/// session state tracker
#[derive(Debug)]
pub struct SessionState {
    /// id
    pub session: ReduxFIFOSession,
    /// configuration
    pub config: ReduxFIFOSessionConfig,
    /// read buffer
    pub read_buf: ReadBuffer,
    /// async notifier
    pub rx_notifier: watch::Sender<usize>,
}

impl SessionState {
    /// Notifies listeners if the rx threshold is reached
    pub fn update_rx_notifier(&self) {
        self.rx_notifier
            .send_replace(self.read_buf.meta.valid_length);
    }

    /// in-place buffer swapper
    pub fn swap_buffers(&mut self, swap_buf: &mut ReadBuffer) {
        core::mem::swap(&mut self.read_buf, swap_buf);
        self.update_rx_notifier();
    }
}

/// Common backend opening parametersb
#[derive(Debug)]
pub struct BackendOpenParams<'a> {
    /// The bus ID assigned to this backend
    pub bus_id: u16,
    /// The bus parameters used to attempt to create the backend
    pub params: &'a str,
    /// The tokio runtime handle with which to spawn background async tasks
    pub runtime: tokio::runtime::Handle,
    /// A copy of the session table
    pub ses_table: Arc<parking_lot::Mutex<SessionTable>>,
}

/// Session controller for a Bus.
#[derive(Debug)]
pub(crate) struct BusController<B: Backend + core::fmt::Debug> {
    bus_id: u16,
    next_session_id: u32,
    params: String,
    backend: B,
    ses_table: Arc<parking_lot::Mutex<SessionTable>>,
    logger: Option<tokio::sync::mpsc::Sender<ReduxFIFOMessage>>,
}
impl<B: Backend> BusController<B> {
    /// Bus constructor
    pub fn new(
        bus_id: u16,
        params: &str,
        runtime: tokio::runtime::Handle,
        open: impl FnOnce(BackendOpenParams<'_>) -> Result<B, Error>,
    ) -> Result<Self, Error> {
        let ses_table = Arc::new(parking_lot::Mutex::new(SessionTable::new(bus_id)));
        Ok(Self {
            bus_id,
            next_session_id: 0,
            params: params.to_string(),
            backend: open(BackendOpenParams {
                bus_id,
                params,
                runtime,
                ses_table: ses_table.clone(),
            })?,
            ses_table: ses_table,
            logger: None,
        })
    }
}

impl<B: Backend> MessageBackend for BusController<B> {
    /// Open a new [`ReduxFIFOSession`] with this backend.
    fn open_session(
        &mut self,
        msg_count: usize,
        config: ReduxFIFOSessionConfig,
    ) -> Result<ReduxFIFOSession, Error> {
        let session_id = self.next_session_id;
        if session_id == u32::MAX {
            return Err(Error::MaxSessionsOpened);
        }
        if msg_count == 0 {
            return Err(Error::InvalidSessionBufferSize);
        }

        let mut ses_table = self.ses_table.lock();
        let session = ReduxFIFOSession::from_parts(session_id, self.bus_id);
        if ses_table.sessions.contains_key(&session) {
            return Err(Error::SessionAlreadyOpened);
        }
        self.backend.start_session(msg_count, &config)?;
        ses_table.sessions.insert(
            session,
            SessionState {
                session,
                config,
                read_buf: ReadBuffer::new(session, msg_count),
                rx_notifier: watch::channel(0).0,
            },
        );

        self.next_session_id += 1;
        Ok(session)
    }
    /// Closes a given [`ReduxFIFOSession`] by its session ID.
    /// This also releases control of the associated memory.
    fn close_session(&mut self, ses: ReduxFIFOSession) -> Result<ReadBuffer, Error> {
        let mut ses_table = self.ses_table.lock();
        Ok(ses_table
            .sessions
            .remove(&ses)
            .ok_or(Error::InvalidSessionID)?
            .read_buf)
    }

    /// Executes a read barrier.
    fn read_barrier(&mut self) -> ReadBarrierCtx<'_> {
        ReadBarrierCtx {
            ses_table: self.ses_table.lock(),
        }
    }
    /// Executes a write barrier.
    /// This executes synchronously.
    ///
    /// The backend does not own the underlying buffers.
    fn write_barrier(&mut self, data: &mut WriteBuffer) {
        data.ready_for_write();
        self.backend.write_messages(data);
        if let Some(logger) = &mut self.logger {
            let written = data.messages_written();
            for msg in data.messages().iter().take(written) {
                let mut tx_msg = msg.clone();
                tx_msg.flags |= ReduxFIFOMessage::FLAG_TX;
                logger.try_send(tx_msg).ok();
            }
        }
    }
    /// Checks if the bus address parameters match this message backend.
    fn params_match(&self, params: &str) -> bool {
        self.backend.params_match(params)
    }

    fn params<'a>(&'a self) -> &'a str {
        &self.params
    }

    fn id_cache(&self) -> IdCache {
        let ses_table = self.ses_table.lock();
        ses_table.id_cache.clone()
    }

    /// Get an RX size notifier for a session.
    fn rx_notifier(&mut self, ses: ReduxFIFOSession) -> Result<watch::Receiver<usize>, Error> {
        let ses_table = self.ses_table.lock();
        if let Some(entry) = ses_table.sessions.get(&ses) {
            Ok(entry.rx_notifier.subscribe())
        } else {
            Err(Error::InvalidSessionID)
        }
    }

    fn sessions(&self) -> Vec<ReduxFIFOSession> {
        let ses_table = self.ses_table.lock();
        ses_table.sessions.keys().cloned().collect()
    }

    fn bus_id(&self) -> u16 {
        self.bus_id
    }

    fn write_single(&mut self, msg: &ReduxFIFOMessage) -> Result<(), Error> {
        if let Some(logger) = &mut self.logger {
            let mut tx_msg = msg.clone();
            tx_msg.flags |= ReduxFIFOMessage::FLAG_TX;
            logger.try_send(tx_msg).ok();
        }

        self.backend.write_single(&msg)
    }

    fn max_packet_size(&self) -> usize {
        self.backend.max_packet_size()
    }

    fn set_logger(&mut self, logger: LoggerTx) {
        let mut ses_table = self.ses_table.lock();
        ses_table.logger = logger.clone();
        self.logger = logger;
    }

    fn describe(&self) -> String {
        self.backend.describe()
    }
}

/// In-progress read barrier handle.
#[must_use]
#[derive(Debug)]
pub struct ReadBarrierCtx<'a> {
    ses_table: parking_lot::MutexGuard<'a, SessionTable>,
}

impl ReadBarrierCtx<'_> {
    /// Swap all buffers during the read barrier operation
    pub fn swap_all<'a>(&mut self, buffers: impl Iterator<Item = &'a mut ReadBuffer>) {
        for b in buffers {
            self.swap(b);
        }
    }

    /// Swap a buffer during the read barrier operation
    pub fn swap(&mut self, buffer: &mut ReadBuffer) {
        let session = buffer.session();
        buffer.ready_for_read();
        if let Some(state) = self.ses_table.sessions.get_mut(&session) {
            state.swap_buffers(buffer);
        } else {
            buffer.set_status(Err(Error::InvalidSessionID));
        }
    }

    /// release the lock (this is just a drop)
    pub fn finish(self) {
        drop(self);
    }
}
