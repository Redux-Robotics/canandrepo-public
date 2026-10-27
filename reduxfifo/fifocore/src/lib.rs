//! core reduxfifo types and backend impls

#![warn(missing_docs)]
use std::sync::Arc;

/// Contains definitions of the error type.
pub mod error;

/// Core FIFO event loop
pub mod fifocore;

/// Backends to the FIFO event loop
pub mod backends;

/// Data structures shared between this and FFI
pub mod data;
pub use data::*;

/// Timing
pub mod timebase;

/// Loggers
pub mod logger;

mod log;
pub use crate::fifocore::FIFOCore;
pub(crate) use crate::log::*;
pub use error::Error as FIFOCoreError;

/// Bus IDs are u16s.
/// This is so for padding reasons.
pub type BusId = u16;
/// Session IDs are u32s.
pub type SessionId = u32;

/// Struct representing data that ReduxFIFO will write onto bus.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct WriteBuffer {
    pub(crate) meta: Box<ReduxFIFOWriteBuffer>,
    pub(crate) msgs: Box<[ReduxFIFOMessage]>,
}

impl WriteBuffer {
    /// creator.
    ///
    /// this takes in a boxed slice, as the messages vec should not change in size after construction.
    pub fn new(bus_id: BusId, messages: Box<[ReduxFIFOMessage]>) -> Self {
        Self {
            meta: Box::new(ReduxFIFOWriteBuffer {
                bus_id,
                status: Ok(()).into(),
                messages_written: 0,
                length: messages.len(),
            }),
            msgs: messages,
        }
    }
    pub(crate) fn ready_for_write(&mut self) {
        self.meta.messages_written = 0;
        self.set_status(Ok(()));
    }
    pub(crate) fn set_status(&mut self, status: Result<(), error::Error>) {
        self.meta.status = status.into();
    }

    /// instance except all the messages are empty.
    pub fn empty(bus_id: u16, count: usize) -> Self {
        Self::new(bus_id, ReduxFIFOMessage::new_boxed_slice(count))
    }

    /// Conjure a write buffer from raw pointers.
    /// Useful with FFI.
    ///
    /// # Safety
    ///
    /// Both pointers should be allocated by ReduxFIFO, or at least via the [`Box`] semantics.
    /// If they are not, things will probably segfault very quickly.
    /// These aren't even _null-checked_.
    pub unsafe fn from_parts(
        metadata: *mut ReduxFIFOWriteBuffer,
        messages: *mut ReduxFIFOMessage,
    ) -> Self {
        unsafe {
            let metadata = Box::from_raw(metadata);
            let length = metadata.length as usize;
            let messages = Box::from_raw(core::ptr::slice_from_raw_parts_mut(messages, length));
            Self {
                meta: metadata,
                msgs: messages,
            }
        }
    }

    /// Split a write buffer into raw pointery bits.
    /// Useful with FFI.
    #[must_use]
    pub fn into_parts(self) -> (*mut ReduxFIFOWriteBuffer, *mut ReduxFIFOMessage, usize) {
        let len = self.meta.length;
        let msg_ptr = Box::into_raw(self.msgs);
        (Box::into_raw(self.meta), msg_ptr as _, len)
    }

    /// Slice view of messages.
    pub fn messages(&self) -> &[ReduxFIFOMessage] {
        &self.msgs
    }

    /// Mutable slice view of messages.
    /// Can be used to rewrite the buffer payload
    pub fn messages_mut(&mut self) -> &mut [ReduxFIFOMessage] {
        &mut self.msgs
    }

    /// Split the write buffer into its components.
    pub fn split(self) -> (Box<ReduxFIFOWriteBuffer>, Box<[ReduxFIFOMessage]>) {
        (self.meta, self.msgs)
    }

    /// messages written
    pub fn messages_written(&self) -> usize {
        self.meta.messages_written
    }

    /// operation status
    pub fn status(&self) -> Result<(), error::Error> {
        self.meta.status.into()
    }
}

/// Managed read buffer.
///
/// This is what gets thrown into reduxfifo sessions
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct ReadBuffer {
    pub(crate) session: ReduxFIFOSession,
    pub(crate) meta: Box<ReduxFIFOReadBuffer>,
    pub(crate) msgs: Box<[ReduxFIFOMessage]>,
}

impl ReadBuffer {
    /// create a new read buffer
    /// this takes an existing session id and a fixed size.
    /// when the size gets overrun, the oldest messages get replaced.
    pub fn new(session: ReduxFIFOSession, size: usize) -> Self {
        Self {
            session,
            meta: Box::new(ReduxFIFOReadBuffer {
                session,
                status: Ok(()).into(),
                next_idx: 0,
                valid_length: 0,
                max_length: size,
            }),
            msgs: ReduxFIFOMessage::new_boxed_slice(size),
        }
    }

    /// In-place resize the buffer, wiping all contents.
    ///
    /// This will internally re-allocate/free the internal memory store and clear it out,
    /// so if you have this smeared across somewhere yet still somehow hold this struct,
    /// **you are boned.**
    ///
    /// (don't do this)
    pub fn resize(&mut self, new_size: usize) {
        self.meta = Box::new(ReduxFIFOReadBuffer {
            session: self.session,
            status: Ok(()).into(),
            next_idx: 0,
            valid_length: 0,
            max_length: new_size,
        });
        self.msgs = ReduxFIFOMessage::new_boxed_slice(new_size);
    }

    /// Conjure a read buffer from raw pointers.
    /// Useful with FFI.
    ///
    /// # Safety
    ///
    /// Both pointers should be allocated by ReduxFIFO, or at least via the [`Box`] and [`Vec`] semantics.
    /// If they are not, things will probably segfault very quickly.
    /// These aren't even _null-checked_.
    pub unsafe fn from_parts(
        metadata: *mut ReduxFIFOReadBuffer,
        messages: *mut ReduxFIFOMessage,
    ) -> Self {
        unsafe {
            let metadata = Box::from_raw(metadata);
            let messages = Box::from_raw(core::ptr::slice_from_raw_parts_mut(
                messages,
                metadata.max_length,
            ));
            Self {
                session: metadata.session,
                meta: metadata,
                msgs: messages,
            }
        }
    }

    /// Split a read buffer into raw pointery bits.
    /// Useful with FFI.
    ///
    /// Will leak memory if not used.
    pub fn into_parts(self) -> (*mut ReduxFIFOReadBuffer, *mut ReduxFIFOMessage, usize) {
        let len = self.meta.max_length;
        let msg_ptr = Box::into_raw(self.msgs);

        (Box::into_raw(self.meta), msg_ptr as _, len)
    }

    pub(crate) fn ready_for_read(&mut self) {
        self.meta.max_length = self.msgs.len();
        self.meta.next_idx = 0;
        self.meta.session = self.session;
        self.meta.status = Ok(()).into();
        self.meta.valid_length = 0;
    }

    /// set status
    pub fn set_status(&mut self, status: Result<(), error::Error>) {
        self.meta.status = status.into();
    }
    /// add a message to the ringbuffer
    pub fn add_message(&mut self, msg: ReduxFIFOMessage) {
        self.msgs[self.meta.next_idx] = msg;
        self.meta.valid_length = self.meta.max_length.min(self.meta.valid_length + 1);
        self.meta.next_idx = (self.meta.next_idx + 1) % self.meta.max_length;
    }

    /// Clear all messages.
    pub fn clear_messages(&mut self) {
        self.meta.valid_length = 0;
    }

    /// associated session
    pub fn session(&self) -> ReduxFIFOSession {
        self.session
    }

    /// Returns a slice over just the valid messages, regardless of message chronology.
    pub fn unordered_valid_messages(&self) -> &[ReduxFIFOMessage] {
        &self.msgs[..self.meta.valid_length]
    }

    /// iterator over valid messages
    pub fn iter(&self) -> ValidMessages<'_> {
        let valid_length = self.meta.valid_length;
        if valid_length < self.meta.max_length {
            ValidMessages {
                buf: self,
                pos: 0,
                left: valid_length,
            }
        } else {
            ValidMessages {
                buf: self,
                pos: self.meta.next_idx,
                left: valid_length,
            }
        }
    }
}

/// Iterator over a [`ReduxFIFOReadBuffer`]'s valid messages, from oldest to newest.
pub struct ValidMessages<'a> {
    /// The buffer reference
    buf: &'a ReadBuffer,
    /// The next position to read from
    pos: usize,
    /// The number of elements left to read.
    left: usize,
}

impl<'a> Iterator for ValidMessages<'a> {
    type Item = &'a ReduxFIFOMessage;

    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 {
            None
        } else {
            let pos = self.pos;
            self.left -= 1;
            self.pos = (self.pos + 1) % (self.buf.meta.valid_length);
            Some(&self.buf.unordered_valid_messages()[pos])
        }
    }
}

/// Managed session handle.
/// When dropped, it will be closed.
#[derive(Debug)]
pub struct Session {
    fifocore: Arc<FIFOCore>,
    session: ReduxFIFOSession,
}
impl Session {
    /// wrap with a fifocore + session
    pub unsafe fn wrap(fifocore: Arc<FIFOCore>, session: ReduxFIFOSession) -> Self {
        Self { fifocore, session }
    }

    /// read buffer
    pub fn read_buffer(&self, size: usize) -> ReadBuffer {
        ReadBuffer::new(self.session, size)
    }

    /// read barrier
    pub fn read_barrier(&self, data: &mut ReadBuffer) -> Result<(), error::Error> {
        self.fifocore
            .read_barrier_single(self.session.bus_id(), data)
    }

    /// rx notifier
    pub fn rx_notifier(&self) -> Result<tokio::sync::watch::Receiver<usize>, error::Error> {
        self.fifocore.rx_notifier(self.session)
    }

    /// session
    pub fn session(&self) -> ReduxFIFOSession {
        self.session
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.fifocore.close_session(self.session);
    }
}
