#![allow(unused)]
use std::sync::Arc;

use fifocore::{FIFOCore, ReduxFIFOSessionConfig};
use first_can_id::{DeviceType, FirstCanId, Manufacturer};

fn main() -> anyhow::Result<()> {
    env_logger::init_from_env(
        env_logger::Env::new().default_filter_or("debug,jni=off,warp=info,hyper=info"),
    );

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("ReduxFIFO")
        .build()
        .expect("could not start ReduxFIFO");

    let fifocore = Arc::new(FIFOCore::new(rt.handle().clone()));
    rt.block_on(async_main(fifocore))
}

async fn async_main(fifocore: Arc<FIFOCore>) -> anyhow::Result<()> {
    // 4 ok, 6 fail?
    let can_device_id = 0;
    println!("Connect to websocket...");
    //let bus_id = fifocore.open_or_get_bus("ws://10.43.22.2:7244/ws/0")?;
    let bus_id = fifocore.open_or_get_bus("slcan:115200:/dev/cu.usbmodem101")?;
    let session = fifocore.open_managed_session(
        bus_id,
        256,
        ReduxFIFOSessionConfig::new(
            FirstCanId::build(
                DeviceType::MotorController,
                Manufacturer::Redux,
                0x0,
                can_device_id,
            )
            .as_u32(),
            FirstCanId::new(0x1fff_0000).as_u32(),
        ),
    )?;

    //let rb = session.read_buffer(256);

    loop {}
}
