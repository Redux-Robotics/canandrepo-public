use std::{sync::Arc, time::Duration};

use parking_lot::Mutex;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::{
    MessageIdBuilder, ReduxFIFOMessage,
    backends::{Backend, BackendOpenParams, SessionTable},
    error::Error,
    log_debug, log_error, log_trace,
};

/// SLCAN backend (cringe!)
#[derive(Debug)]
pub struct SlcanBackend {
    params: Params,
    tx_queue: tokio::sync::mpsc::Sender<ReduxFIFOMessage>,
    run_task: tokio::task::JoinHandle<()>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Params {
    path: String,
    baud: u32,
}

fn split_once<'a>(s: &'a str, d: &str) -> Result<(&'a str, &'a str), Error> {
    s.split_once(d).ok_or(Error::InvalidBusParams)
}
impl SlcanBackend {
    fn parse_params(s: &str) -> Result<Params, Error> {
        // slcan:[baud].[path]
        let (backend_type, backend_args) = split_once(s, ":")?;
        if backend_type != "slcan" {
            return Err(Error::BusNotSupported);
        }
        let (baud_str, path) = split_once(backend_args, ":")?;
        let baud = baud_str
            .parse::<u32>()
            .map_err(|_| Error::InvalidBusParams)?;

        Ok(Params {
            path: path.to_string(),
            baud,
        })
    }

    /// Opener.
    pub fn open(
        BackendOpenParams {
            bus_id,
            params,
            runtime,
            ses_table,
        }: BackendOpenParams<'_>,
    ) -> Result<Self, Error> {
        log_debug!("Attempt to open slcan...");
        let params = Self::parse_params(params)?;
        log_debug!("Params parsed: {params:?}");

        let stream =
            tokio_serial::SerialStream::open(&tokio_serial::new(&params.path, params.baud))
                .map_err(|e| {
                    log_error!(
                        "Failed to open slcan bus {} @ {} baud: {e}",
                        params.path,
                        params.baud
                    );
                    Error::FailedToOpenBus
                })?;

        let (tx_queue_send, tx_queue_recv) = tokio::sync::mpsc::channel(128);

        Ok(Self {
            params: params.clone(),
            tx_queue: tx_queue_send,
            run_task: runtime.spawn(run_backend_wrapper(
                params,
                stream,
                tx_queue_recv,
                bus_id,
                ses_table,
            )),
        })
    }
}

impl Backend for SlcanBackend {
    fn start_session(
        &mut self,
        _msg_count: usize,
        _config: &crate::ReduxFIFOSessionConfig,
    ) -> Result<(), crate::error::Error> {
        Ok(())
    }

    fn write_single(&mut self, msg: &crate::ReduxFIFOMessage) -> Result<(), crate::error::Error> {
        self.tx_queue
            .try_send(*msg)
            .map_err(|_| Error::BusBufferFull)
    }

    fn params_match(&self, params: &str) -> bool {
        if let Ok(params) = Self::parse_params(params) {
            params == self.params
        } else {
            false
        }
    }

    fn max_packet_size(&self) -> usize {
        8
    }

    fn describe(&self) -> String {
        format!("slcan:{}.{}", self.params.baud, self.params.path)
    }
}

impl Drop for SlcanBackend {
    fn drop(&mut self) {
        self.run_task.abort();
    }
}

enum NextOperation {
    RxData(usize),
    TxMessage(ReduxFIFOMessage),
}

async fn run_backend_wrapper(
    params: Params,
    stream: tokio_serial::SerialStream,
    tx_queue: tokio::sync::mpsc::Receiver<ReduxFIFOMessage>,
    bus_id: u16,
    sessions: Arc<Mutex<SessionTable>>,
) {
    if let Err(e) = run_backend(stream, tx_queue, bus_id, sessions).await {
        log_error!(
            "slcan backend {bus_id}: {} @ {} died: {e}",
            params.path,
            params.baud
        );
    }
}

async fn run_backend(
    mut stream: tokio_serial::SerialStream,
    mut tx_queue: tokio::sync::mpsc::Receiver<ReduxFIFOMessage>,
    bus_id: u16,
    sessions: Arc<Mutex<SessionTable>>,
) -> Result<(), anyhow::Error> {
    log_trace!("slcan: start backend for {bus_id}");
    let mut buf = bytes::BytesMut::with_capacity(1024);
    let mut state = RxState2 {
        state: RxState::PendStart,
        bus_id,
    }; //RxStateMachine::new(bus_id);
    let mut tx_buf = std::io::Cursor::new([0_u8; 32]);
    stream.write_all(b"\r\r\rC\r\r\r").await?;
    tokio::time::sleep(Duration::from_millis(20)).await;
    stream.try_read(&mut buf).ok();
    buf.clear();

    stream.write_all(b"S8\r").await?;
    stream.write_all(b"O\r").await?;

    loop {
        buf.clear();
        let next_op = tokio::select! {
            rx = stream.read_buf(&mut buf) => {
                NextOperation::RxData(rx?)
            }
            tx = tx_queue.recv() => {
                let Some(msg) = tx else { return Ok(()); };
                NextOperation::TxMessage(msg)
            }
        };
        match next_op {
            NextOperation::RxData(read_len) => {
                let (mut already_read, mut maybe_msg) = state.ingest(&buf[..read_len]);

                if maybe_msg.is_some() {
                    let mut ses_lock = sessions.lock();
                    while let Some(mut msg) = maybe_msg.take() {
                        msg.timestamp = crate::timebase::now_ns() as u64;
                        ses_lock.ingest_message(msg);
                        let (read, maybe_msg2) = state.ingest(&buf[already_read..read_len]);
                        maybe_msg = maybe_msg2;
                        already_read += read;
                    }
                }
            }
            NextOperation::TxMessage(msg) => {
                serialize_into(&mut tx_buf, &msg)?;
                stream
                    .write_all(&tx_buf.get_ref()[..tx_buf.position() as usize])
                    .await?;
            }
        }
    }
}

fn serialize_into(
    tx_buf: &mut std::io::Cursor<[u8; 32]>,
    msg: &crate::ReduxFIFOMessage,
) -> anyhow::Result<()> {
    use std::io::Write as _;
    let tx = match (msg.rtr(), msg.short_id()) {
        (false, false) => b'T',
        (false, true) => b't',
        (true, false) => b'R',
        (true, true) => b'r',
    };
    tx_buf.set_position(0);
    tx_buf.write_all(&[tx])?;
    if msg.short_id() {
        write!(tx_buf, "{:03X}", msg.message_id)?;
    } else {
        write!(tx_buf, "{:08X}", msg.message_id)?;
    }

    if !msg.rtr() {
        let len = msg.data_slice().len().min(8);
        write!(tx_buf, "{len}")?;
        for byte in &msg.data_slice()[..len] {
            write!(tx_buf, "{byte:02X}")?;
        }
    }
    tx_buf.write_all(b"\r")?;
    Ok(())
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum FrameType {
    Data2a,
    Data2b,
    Rtr2a,
    Rtr2b,
}
impl FrameType {
    const fn short(self) -> bool {
        matches!(self, Self::Data2a | Self::Rtr2a)
    }
    const fn remote(self) -> bool {
        matches!(self, Self::Rtr2a | Self::Rtr2b)
    }
}

enum RxState {
    PendStart,
    FillId(FrameType, usize, [u8; 9]),
    FillData(u32, u8, usize, [u8; 8]),
    PendDelimiter,
}

struct RxState2 {
    state: RxState,
    bus_id: u16,
}

impl RxState2 {
    pub fn ingest(&mut self, data: &[u8]) -> (usize, Option<ReduxFIFOMessage>) {
        for (i, &byte) in data.iter().enumerate() {
            if byte == b'\r' {
                self.state = RxState::PendStart;
                continue;
            }
            match &mut self.state {
                RxState::PendStart => {
                    let frame_type = match byte {
                        b't' => Some(FrameType::Data2a),
                        b'T' => Some(FrameType::Data2b),
                        b'r' => Some(FrameType::Rtr2a),
                        b'R' => Some(FrameType::Rtr2b),
                        _ => None,
                    };
                    if let Some(frame_type) = frame_type {
                        self.state = RxState::FillId(frame_type, 0, [0_u8; _]);
                    }
                }
                RxState::FillId(frame_type, len, buf) => {
                    buf[*len] = byte;
                    *len += 1;
                    let (id, dlc) = if frame_type.short() && *len == 4 {
                        let id = from_bcx(buf[0])
                            .and_then(|msb| (msb <= 0x7).then_some(msb as u32))
                            .and_then(|msb| from_bcx(buf[1]).map(|v| (msb << 4) | (v as u32)))
                            .and_then(|msb| from_bcx(buf[2]).map(|v| (msb << 4) | (v as u32)));
                        let dlc = from_bcx(buf[3]).and_then(|d| (d <= 8).then_some(d));
                        (id, dlc)
                    } else if *len == 9 {
                        let id = from_bcx(buf[0])
                            .and_then(|msb| (msb <= 0x1).then_some(msb as u32))
                            .and_then(|msb| from_bcx(buf[1]).map(|v| (msb << 4) | (v as u32)))
                            .and_then(|msb| from_bcx(buf[2]).map(|v| (msb << 4) | (v as u32)))
                            .and_then(|msb| from_bcx(buf[3]).map(|v| (msb << 4) | (v as u32)))
                            .and_then(|msb| from_bcx(buf[4]).map(|v| (msb << 4) | (v as u32)))
                            .and_then(|msb| from_bcx(buf[5]).map(|v| (msb << 4) | (v as u32)))
                            .and_then(|msb| from_bcx(buf[6]).map(|v| (msb << 4) | (v as u32)))
                            .and_then(|msb| from_bcx(buf[7]).map(|v| (msb << 4) | (v as u32)));
                        let dlc = from_bcx(buf[8]).and_then(|d| (d <= 8).then_some(d));
                        (id, dlc)
                    } else {
                        continue;
                    };

                    if let (Some(id), Some(dlc)) = (id, dlc) {
                        let id = MessageIdBuilder::new(id)
                            .short_id(frame_type.short())
                            .rtr(frame_type.remote())
                            .build();
                        if frame_type.remote() || dlc == 0 {
                            self.state = RxState::PendDelimiter;
                            return (
                                i,
                                Some(ReduxFIFOMessage::id_data(
                                    self.bus_id,
                                    id,
                                    [0_u8; _],
                                    dlc,
                                    0,
                                )),
                            );
                        } else {
                            self.state = RxState::FillData(id, dlc, 0, [0_u8; _]);
                        }
                    } else {
                        self.state = RxState::PendDelimiter;
                    }
                }
                RxState::FillData(id, dlc, read, buf) => {
                    let Some(value) = from_bcx(byte) else {
                        self.state = RxState::PendDelimiter;
                        continue;
                    };
                    if read.is_multiple_of(2) {
                        buf[*read / 2] |= value << 4;
                    } else {
                        buf[*read / 2] |= value & 0xf;
                    }
                    *read += 1;
                    if *read >= (*dlc as usize) * 2 {
                        let mut data = [0_u8; _];
                        data[..8].copy_from_slice(buf);
                        let (id, dlc) = (*id, *dlc);
                        self.state = RxState::PendDelimiter;
                        return (
                            i,
                            Some(ReduxFIFOMessage::id_data(self.bus_id, id, data, dlc, 0)),
                        );
                    }
                }
                RxState::PendDelimiter => {}
            }
        }

        (data.len(), None)
    }
}

fn from_bcx(a: u8) -> Option<u8> {
    let a_upper = a.to_ascii_uppercase();
    if a >= b'0' && a <= b'9' {
        Some(a - b'0')
    } else if a_upper >= b'A' && a_upper <= b'F' {
        Some(a_upper - b'A' + 10u8)
    } else {
        None
    }
}
