#![allow(non_snake_case)]
use core::ptr::NonNull;
use std::{ffi::CStr, time::Duration};

use crate::INSTANCE;
use crate::log_debug;

use fifocore::backends::ReadBarrierCtx;

use fifocore::{
    ReadBuffer, ReduxFIFOMessage, ReduxFIFOReadBuffer, ReduxFIFOSession, ReduxFIFOSessionConfig,
    ReduxFIFOStatus, ReduxFIFOVersion, ReduxFIFOWriteBuffer, WriteBuffer, error::Error,
};

#[repr(C)]
struct ReduxFIFOReadBufferFFI {
    meta: *mut ReduxFIFOReadBuffer,
    data: *mut ReduxFIFOMessage,
}

impl ReduxFIFOReadBufferFFI {
    fn read_barrier(&mut self, ctx: &mut ReadBarrierCtx<'_>) {
        let mut rb = unsafe { ReadBuffer::from_parts(self.meta, self.data) };
        ctx.swap(&mut rb);
        let (meta, data, _) = rb.into_parts();
        self.meta = meta;
        self.data = data;
    }
}

#[repr(C)]
struct ReduxFIFOWriteBufferFFI {
    meta: *mut ReduxFIFOWriteBuffer,
    data: *mut ReduxFIFOMessage,
}

/// Returns the version number. This number is unique per version.
///
/// Minor version is bits 0-7
/// Major version is bits 8-15
/// Year is bits 16-30
#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_GetVersion() -> u32 {
    ReduxFIFOVersion::version().serialized()
}

/// Returns a null-terminated UTF-8 error message string.
#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_ErrorMessage(status: i32) -> *const libc::c_char {
    match Error::from_code(status) {
        Ok(()) => c"Ok",
        Err(e) => e.cstr_message(),
    }
    .as_ptr()
}

/// Inits the Redux CANLink server that serves the frontend's websocket and provides CAN messages to the vendordep.
/// This is generally called by the CanandEventLoop in either C++ or Java and doesn't need to be directly called.
/// This function is idempotent and will do nothing if called multiple times.
///
/// Return 0 on success, -1 on already started
#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_StartServer() -> i32 {
    crate::legacy::ReduxCore_InitServer()
}

/// Stops the Redux CANLink server.
/// This is called by CanandEventLoop to stop CANLink.
///
/// Return 0 on success, -1 on already stopped
///
#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_StopServer() -> i32 {
    crate::legacy::ReduxCore_StopServer()
}

/// C ABI open bus
#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_OpenBus(
    bus_address: *const libc::c_char,
    bus_id: *mut u16,
) -> ReduxFIFOStatus {
    if bus_address.is_null() {
        return Err(Error::NullArgument).into();
    }

    let Ok(params) = unsafe { CStr::from_ptr(bus_address) }.to_str() else {
        return Err(Error::InvalidBus).into();
    };
    log_debug!("FFI open bus: {params}");
    INSTANCE
        .open_or_get_bus(params)
        .map(|id| unsafe {
            *bus_id = id;
        })
        .into()
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_CloseBus(bus_id: u16) -> ReduxFIFOStatus {
    log_debug!("FFI close bus: {bus_id}");
    INSTANCE.close_bus(bus_id).into()
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_OpenSession(
    bus_id: u16,
    msg_count: usize,
    config: *const ReduxFIFOSessionConfig,
    session_id: *mut ReduxFIFOSession,
) -> ReduxFIFOStatus {
    if config.is_null() || session_id.is_null() {
        return Err(Error::NullArgument).into();
    }

    INSTANCE
        .open_session(bus_id, msg_count as usize, unsafe { config.read() })
        .map(|ses| unsafe {
            *session_id = ses;
        })
        .into()
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_CloseSession(session: ReduxFIFOSession) -> ReduxFIFOStatus {
    INSTANCE.close_session(session).map(|_| ()).into()
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_AllocateReadBuffer(
    session: ReduxFIFOSession,
    msg_count: usize,
) -> ReduxFIFOReadBufferFFI {
    let (meta, data, _len) = ReadBuffer::new(session, msg_count).into_parts();
    ReduxFIFOReadBufferFFI { meta, data }
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_FreeReadBuffer(buffer: ReduxFIFOReadBufferFFI) {
    unsafe {
        drop(ReadBuffer::from_parts(buffer.meta, buffer.data));
    }
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_AllocateWriteBuffer(
    bus_id: u16,
    msg_count: usize,
) -> ReduxFIFOWriteBufferFFI {
    let (meta, data, _len) =
        WriteBuffer::new(bus_id, ReduxFIFOMessage::new_boxed_slice(msg_count)).into_parts();
    ReduxFIFOWriteBufferFFI { meta, data }
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_FreeWriteBuffer(buffer: ReduxFIFOWriteBufferFFI) {
    unsafe {
        drop(WriteBuffer::from_parts(buffer.meta, buffer.data));
    }
}

/// Serves as a read barrier; this yields filled message buffers to the user program while
/// accepting new buffers to write to until the next ReduxFIFO_ReadBarrier call.
///
/// For each ReduxFIFO_Buffer struct, the driver will swap the buffer currently associated for the session with
/// the new passed in buffer and will start filling that memory with new messages.
///
/// The previous buffer will have its `valid_length` and `next_idx` and `status` header fields updated with relevant data.
/// These can be used with the `buf.data` pointer to read out messages.
///
/// This message buffer swapping technique allows for double-buffering without excessive copy operations.
/// To ensure memory safety, the user application should not touch a buffer currently in use by the driver; in Rust terms, the memory
/// should be "forgotten" until it is returned via the next read barrier call.
///
/// @param[in] bus_id The bus that all read buffers will attempt to get swapped with.
/// @param[in] buffers the array of buffers to swap in
/// @param[in] buffers_len the length of buffers
/// @return current time in microseconds
#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_ReadBarrier(
    bus_id: u16,
    buffers: *mut ReduxFIFOReadBufferFFI,
    session_count: libc::size_t,
) -> ReduxFIFOStatus {
    let Some(buffers) = NonNull::new(buffers) else {
        return Err(Error::NullArgument).into();
    };
    // SAFETY: don't lie to me pls
    let meta = unsafe { NonNull::slice_from_raw_parts(buffers, session_count as usize).as_mut() };

    INSTANCE
        .read_barrier(bus_id, |ctx| {
            for buffer_ffi in meta {
                buffer_ffi.read_barrier(ctx);
            }
        })
        .into()
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_ReadBarrierMultiBus(
    buffers: *const *mut ReduxFIFOReadBufferFFI,
    buffers_lengths: *const libc::size_t,
    buffer_count: libc::size_t,
) -> ReduxFIFOStatus {
    if buffers.is_null() || buffers_lengths.is_null() {
        return Err(Error::NullArgument).into();
    }
    let metas = unsafe { core::slice::from_raw_parts(buffers, buffer_count as usize) };
    let lengths = unsafe { core::slice::from_raw_parts(buffers_lengths, buffer_count as usize) };

    INSTANCE
        .with_buses::<'_, Result<(), Error>>(|mut buses| {
            for meta_slice in metas
                .iter()
                .zip(lengths)
                .map(|(meta_ptr, len)| unsafe { core::slice::from_raw_parts_mut(*meta_ptr, *len) })
            {
                let Some(bus_id) = meta_slice
                    .first()
                    .and_then(|v| unsafe { v.meta.as_ref() })
                    .map(|v| v.session.bus_id())
                else {
                    continue;
                };
                let Some(bus) = buses.get_mut(&bus_id) else {
                    return Err(Error::InvalidBus);
                };
                let mut rb = bus.read_barrier();
                for meta in meta_slice {
                    meta.read_barrier(&mut rb);
                }
                rb.finish();
            }

            Ok(())
        })
        .into()
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_WriteBarrier(
    meta: *mut ReduxFIFOWriteBufferFFI,
    session_count: libc::size_t,
) -> ReduxFIFOStatus {
    if meta.is_null() {
        return Err(Error::NullArgument).into();
    }
    let meta = unsafe { core::slice::from_raw_parts_mut(meta, session_count as usize) };
    INSTANCE.write_barrier(
        meta.iter().map(|m| {
            core::mem::ManuallyDrop::new(unsafe { WriteBuffer::from_parts(m.meta, m.data) })
        }),
    );

    Ok(()).into()
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_WriteSingle(msg: *const ReduxFIFOMessage) -> ReduxFIFOStatus {
    unsafe { msg.as_ref() }
        .map_or(Err(Error::NullArgument), |msg| INSTANCE.write_single(msg))
        .into()
}

#[unsafe(no_mangle)]
extern "C" fn ReduxFIFO_WaitForThreshold(
    session: ReduxFIFOSession,
    threshold: usize,
    timeout_ms: u64,
    msg_count: *mut usize,
) -> ReduxFIFOStatus {
    let msg_count = unsafe { msg_count.as_mut() };
    let mut notifier = match INSTANCE.rx_notifier(session) {
        Ok(n) => n,
        Err(e) => {
            return Err(e).into();
        }
    };

    INSTANCE
        .runtime()
        .block_on((async move || match tokio::time::timeout(
            Duration::from_millis(timeout_ms.into()),
            notifier.wait_for(|size| *size > threshold),
        )
        .await
        {
            Ok(Ok(p)) => {
                msg_count.map(|r| {
                    *r = *p;
                });
                drop(p);

                Ok(())
            }
            Ok(Err(_)) => Err(Error::InvalidSessionID),
            Err(_) => Err(Error::MessageReceiveTimeout),
        })())
        .into()
}
