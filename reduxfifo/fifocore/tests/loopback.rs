//! Regression tests for the shared-named loopback backend.

use std::sync::Arc;

use fifocore::{FIFOCore, ReduxFIFOMessage, ReduxFIFOSessionConfig};

fn core() -> (tokio::runtime::Runtime, Arc<FIFOCore>) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let core = Arc::new(FIFOCore::new(rt.handle().clone()));
    (rt, core)
}

#[test]
fn loopback_delivers_across_ports_on_receiving_bus() {
    let (_rt, core) = core();
    let host = core.open_or_get_bus("lo:host.net0").unwrap();
    let device = core.open_or_get_bus("lo:device.net0").unwrap();
    assert_ne!(host, device);

    let cfg = ReduxFIFOSessionConfig::default();
    let host_session = core.open_managed_session(host, 8, cfg).unwrap();
    let device_session = core.open_managed_session(device, 8, cfg).unwrap();
    let mut host_buf = host_session.read_buffer(8);
    let mut device_buf = device_session.read_buffer(8);

    core.write_single(&ReduxFIFOMessage::id_data(host, 0x0e_0001, [0u8; 64], 8, 0))
        .unwrap();
    core.read_barrier_single(host, &mut host_buf).unwrap();
    core.read_barrier_single(device, &mut device_buf).unwrap();

    assert_eq!(
        host_buf.iter().count(),
        0,
        "loopback must not deliver a message back to its sending port"
    );
    let received: Vec<_> = device_buf.iter().collect();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].message_id, 0x0e_0001);
    assert_eq!(
        received[0].bus_id, device,
        "delivered message must be tagged with the receiving bus id"
    );
    assert_ne!(
        received[0].timestamp, 0,
        "delivered message must carry a timestamp"
    );

    // And the other direction, to catch one-sided fixes.
    core.write_single(&ReduxFIFOMessage::id_data(
        device, 0x0e_0002, [0u8; 64], 8, 0,
    ))
    .unwrap();
    core.read_barrier_single(host, &mut host_buf).unwrap();
    core.read_barrier_single(device, &mut device_buf).unwrap();

    assert_eq!(device_buf.iter().count(), 0);
    let received: Vec<_> = host_buf.iter().collect();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].message_id, 0x0e_0002);
    assert_eq!(received[0].bus_id, host);
    assert_ne!(received[0].timestamp, 0);
}
