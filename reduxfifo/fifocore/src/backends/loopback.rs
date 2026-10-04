use std::sync::Arc;

use parking_lot::Mutex;

use crate::{
    backends::{Backend, BackendOpen, SessionTable},
    error::Error,
    log_debug,
};

#[derive(Debug)]
pub struct LoopBackend {
    ses_table: Arc<Mutex<SessionTable<()>>>,
    key: String,
}

impl LoopBackend {
    /// Loopback backend
    pub fn open(
        bus_id: u16,
        params: &str,
        ses_table: Arc<Mutex<SessionTable<()>>>,
    ) -> Result<Self, Error> {
        log_debug!("open loopback {params}: {bus_id}");

        Ok(Self {
            key: params.to_string(),
            ses_table,
        })
    }
}

impl Backend for LoopBackend {
    type State = ();

    fn start_session(
        &mut self,
        _msg_count: u32,
        _config: &crate::ReduxFIFOSessionConfig,
    ) -> Result<Self::State, Error> {
        Ok(())
    }

    fn write_messages(&mut self, messages: &mut crate::WriteBuffer) {
        let mut ses_table = self.ses_table.lock();
        for msg in messages.messages() {
            ses_table.ingest_message(*msg);
        }
        messages.meta.messages_written = messages.messages().len() as _;
        messages.set_status(Ok(()));
    }

    fn write_single(&mut self, msg: &crate::ReduxFIFOMessage) -> Result<(), Error> {
        let mut ses_table = self.ses_table.lock();
        ses_table.ingest_message(*msg);
        Ok(())
    }

    fn params_match(&self, params: &str) -> bool {
        params == self.key
    }

    fn max_packet_size(&self) -> usize {
        64
    }

    fn describe(&self) -> String {
        self.key.clone()
    }
}

impl BackendOpen for LoopBackend {
    fn open(
        _bus_id: u16,
        params: &str,
        _runtime: tokio::runtime::Handle,
        ses_table: Arc<parking_lot::Mutex<SessionTable<Self::State>>>,
    ) -> Result<Self, Error> {
        Ok(Self {
            ses_table,
            key: params.to_string(),
        })
    }
}
