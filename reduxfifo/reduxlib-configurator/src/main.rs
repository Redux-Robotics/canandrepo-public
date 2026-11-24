//! Socket-activated ReduxFIFO server backing the ReduxLib CAN ID configurator.

use std::os::fd::FromRawFd as _;
use std::sync::Arc;

use anyhow::Context as _;
use fifocore::FIFOCore;

/// File descriptor of the first socket passed by systemd.
const SD_LISTEN_FDS_START: i32 = 3;

fn main() -> anyhow::Result<()> {
    env_logger::init_from_env(
        env_logger::Env::new().default_filter_or("debug,jni=off,hyper=debug"),
    );

    // attempt to get the FD from systemd
    let listen_pid = std::env::var("LISTEN_PID")?;
    let listen_fds = std::env::var("LISTEN_FDS")?;

    // Guard against these variables leaking in from an unrelated parent process.
    anyhow::ensure!(
        listen_pid.parse::<u32>()? == std::process::id(),
        "LISTEN_PID != current running PID!"
    );

    let listen_fds = listen_fds.parse::<i32>().context("Invalid LISTEN_FDS")?;
    anyhow::ensure!(
        listen_fds == 1,
        "expected exactly one socket from systemd, got {listen_fds}"
    );

    // SAFETY: systemd socket activation asserts that fd 3 is an open listening socket
    // and transfers its ownership to the service process.
    let listener = unsafe { std::net::TcpListener::from_raw_fd(SD_LISTEN_FDS_START) };
    listener.set_nonblocking(true)?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("ReduxFIFO")
        .build()
        .expect("could not start ReduxFIFO");

    let fifocore = Arc::new(FIFOCore::new(rt.handle().clone()));
    rt.block_on(async_main(fifocore, listener))
}

async fn async_main(
    fifocore: Arc<FIFOCore>,
    listener: std::net::TcpListener,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::from_std(listener)?;

    let (shutdown_send, shutdown_recv) = tokio::sync::watch::channel(false);
    let web_task = fifocore
        .runtime()
        .spawn(canandmiddleware::rest_server::run_web_server(
            listener,
            fifocore.clone(),
            shutdown_recv,
        ));

    wait_for_term().await?;
    let _ = shutdown_send.send(true);
    web_task.await?;
    Ok(())
}

#[cfg(unix)]
async fn wait_for_term() -> anyhow::Result<()> {
    let mut signal_future =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {},
        _ = signal_future.recv() => {}
    }
    Ok(())
}

#[cfg(not(unix))]
async fn wait_for_term() -> anyhow::Result<()> {
    // sonion WHAT
    tokio::signal::ctrl_c().await?;
    Ok(())
}
