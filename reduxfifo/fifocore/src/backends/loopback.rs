use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use rustc_hash::FxHashMap;

use crate::{
    backends::{Backend, BackendOpenParams, SessionTable},
    error::Error,
    log_debug,
    timebase::now_ns,
};

/// Bus matrix
pub type LoopbackBusMatrix = Arc<Mutex<FxHashMap<String, LoopbackBusPortMap>>>;
/// Bus port map
pub type LoopbackBusPortMap = Arc<Mutex<FxHashMap<String, Weak<Mutex<SessionTable>>>>>;

/// Loopback backend.
///
/// Buses are of the form
/// ```ignore
/// lo:[port_name].[bus_name]
/// ```
///
/// e.g. `lo:host.loop0`
///
/// Loopback buses are modeled as shared named buses with multiple ports on them.
/// E.g. if another bus is opened with `lo:device.loop0`, all messages sent on `lo:device.loop0`
/// will be received on `lo:host.loop0` and vice versa.
///
/// This exists so that sessions on `lo:device.loop0` will not receive messages sent onto `lo:device.loop0`,
/// allowing for multiple simulated devices to have their own unique view of a bus.
#[derive(Debug)]
pub struct LoopBackend {
    #[allow(unused)]
    ses_table: Arc<Mutex<SessionTable>>,
    bus_ports: LoopbackBusPortMap,
    params: String,
    port_name: String,
}

impl LoopBackend {
    /// Loopback backend
    pub fn open(
        BackendOpenParams {
            bus_id,
            params,
            ses_table,
            ..
        }: BackendOpenParams<'_>,
        loopback_buses: &LoopbackBusMatrix,
    ) -> Result<Self, Error> {
        let (backend_type, backend_args) = params.split_once(":").ok_or(Error::InvalidBusParams)?;
        if backend_type != "lo" {
            return Err(Error::BusNotSupported);
        }
        let (port_name, net_name) = backend_args
            .split_once(".")
            .ok_or(Error::InvalidBusParams)?;
        let port_name = port_name.to_string();
        let net_name = net_name.to_string();
        let bus_ports = loopback_buses.lock().entry(net_name).or_default().clone();
        bus_ports
            .lock()
            .insert(port_name.clone(), Arc::downgrade(&ses_table));

        log_debug!("open loopback {params}: {bus_id}");

        Ok(Self {
            ses_table,
            bus_ports,
            params: params.to_string(),
            port_name,
        })
    }

    fn apply_to_ports(&mut self, mut f: impl FnMut(Arc<Mutex<SessionTable>>)) {
        self.bus_ports.lock().retain(|k, v| {
            if *k == self.port_name {
                true
            } else if let Some(s) = v.upgrade() {
                f(s);
                true
            } else {
                false
            }
        });
    }
}

impl Backend for LoopBackend {
    fn start_session(
        &mut self,
        _msg_count: usize,
        _config: &crate::ReduxFIFOSessionConfig,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn write_messages(&mut self, messages: &mut crate::WriteBuffer) {
        self.apply_to_ports(|s| {
            let mut ses_table = s.lock();
            let bus_id = ses_table.bus_id;
            for msg in messages.messages() {
                let mut msg = *msg;
                // Messages arrive on the receiving bus, not the sending one.
                msg.bus_id = bus_id;
                if msg.timestamp == 0 {
                    msg.timestamp = now_ns() as u64;
                }
                ses_table.ingest_message(msg);
            }
        });
        messages.meta.messages_written = messages.messages().len() as _;
        messages.set_status(Ok(()));
    }

    fn write_single(&mut self, msg: &crate::ReduxFIFOMessage) -> Result<(), Error> {
        self.apply_to_ports(|s| {
            let mut ses_table = s.lock();
            let mut msg = *msg;
            msg.bus_id = ses_table.bus_id;
            if msg.timestamp == 0 {
                msg.timestamp = now_ns() as u64;
            }
            ses_table.ingest_message(msg);
        });
        Ok(())
    }

    fn params_match(&self, params: &str) -> bool {
        params == self.params
    }

    fn max_packet_size(&self) -> usize {
        64
    }

    fn describe(&self) -> String {
        self.params.clone()
    }
}
