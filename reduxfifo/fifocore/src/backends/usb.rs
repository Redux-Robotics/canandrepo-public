use std::{
    sync::{Arc, Weak},
    time::Duration,
};

use futures::StreamExt;
use nusb::{DeviceInfo, Endpoint, hotplug::HotplugEvent};
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use tokio::{sync::watch, task::JoinHandle};

use crate::{ReduxFIFOMessage, backends::SessionTable, error::Error, log_trace};

/// USB device id
#[derive(Debug, PartialEq, Eq, Clone, Hash)]
pub struct UsbDeviceId {
    /// Vendor ID
    pub vid: u16,
    /// Device ID
    pub pid: u16,
    /// Serial number of the device.
    /// This is mandatory to disambiguate devices.
    pub serial_numer: String,
}

impl UsbDeviceId {
    /// new
    pub const fn new(vid: u16, pid: u16, serial: String) -> Self {
        Self {
            vid,
            pid,
            serial_numer: serial,
        }
    }

    /// Maybe create a device ID from device info.
    ///
    /// (Fails if there's no serial number.)
    pub fn from_devinfo(value: &DeviceInfo) -> Option<Self> {
        Some(Self {
            vid: value.vendor_id(),
            pid: value.product_id(),
            serial_numer: value.serial_number()?.to_string(),
        })
    }

    /// Checks if it matches nusb description
    pub fn matches_devinfo(&self, info: &DeviceInfo) -> bool {
        self.vid == info.vendor_id()
            && self.pid == info.product_id()
            && match info.serial_number() {
                Some(serial) => self.serial_numer == serial,
                // no serial string: only an empty requested serial can match.
                None => self.serial_numer.is_empty(),
            }
    }
}

/// USB session handle runtime data
pub struct UsbDevice {
    /// Device id
    pub device_id: UsbDeviceId,
    /// Watcher of new devinfo
    pub devinfo_watch: watch::Receiver<Option<DeviceInfo>>,
}

impl UsbDevice {
    /// wait for new devinfo
    pub async fn devinfo(&mut self) -> Result<DeviceInfo, Error> {
        if let Some(info) = self.rescan().await {
            return Ok(info);
        }
        loop {
            match tokio::time::timeout(Duration::from_secs(1), self.devinfo_watch.changed()).await {
                Ok(Ok(())) => {
                    if let Some(d) = self.devinfo_watch.borrow_and_update().clone() {
                        return Ok(d);
                    }
                }
                Ok(Err(_)) => {
                    return Err(Error::UsbClosed);
                }
                Err(_) => {
                    if let Some(devinfo) = self.rescan().await {
                        return Ok(devinfo);
                    }
                }
            }
        }
    }

    /// scan for matching devices.
    async fn rescan(&self) -> Option<DeviceInfo> {
        log::trace!(target: "reduxfifo::usb", "Scan devices triggered");
        if let Ok(device_iter) = nusb::list_devices().await {
            for device_info in device_iter {
                if self.device_id.matches_devinfo(&device_info) {
                    log::trace!(target: "reduxfifo::usb", "Found device: {device_info:?}");
                    return Some(device_info);
                }
            }
        };
        None
    }
}

pub(crate) type BulkOut = Endpoint<nusb::transfer::Bulk, nusb::transfer::Out>;
pub(crate) type BulkIn = Endpoint<nusb::transfer::Bulk, nusb::transfer::In>;
pub(crate) type Sessions = Arc<Mutex<FxHashMap<u16, Arc<Mutex<SessionTable>>>>>;
type TxSender = tokio::sync::mpsc::Sender<(ReduxFIFOMessage, u16)>;
type TxReceiver = tokio::sync::mpsc::Receiver<(ReduxFIFOMessage, u16)>;

/// This is always gonna live in an Arc of some sort.
#[derive(Debug)]
pub struct UsbSession {
    device_id: UsbDeviceId,
    devinfo_sender: watch::Sender<Option<DeviceInfo>>,
    msg_tx: TxSender,
    task_handle: JoinHandle<()>,
    tag: String,
    meta_sessions: Sessions,
}

impl UsbSession {
    /// devid matches
    pub fn device_id_matches(&self, other: &UsbDeviceId) -> bool {
        &self.device_id == other
    }

    /// message tx sender
    pub fn msg_tx(&self) -> &TxSender {
        &self.msg_tx
    }

    /// debug usage?
    pub fn tag(&self) -> &str {
        &self.tag
    }
}

impl Drop for UsbSession {
    fn drop(&mut self) {
        self.task_handle.abort();
    }
}

/// This holds all the devinfo sessions.
/// Dropping the [`UsbSession`] will stop hotplug watching for that device.
#[derive(Debug)]
pub struct UsbEventLoop {
    /// usb devices list?
    pub devices: Vec<Weak<UsbSession>>,
    /// Known USB device IDs
    pub known: FxHashMap<nusb::DeviceId, UsbDeviceId>,
}

impl UsbEventLoop {
    /// new
    pub fn new() -> Self {
        Self {
            devices: Vec::new(),
            known: FxHashMap::default(),
        }
    }

    /// Indicates that a USB device is to be watched for new or existing connections.
    pub fn open<
        R: Future<Output = ()> + Send + 'static,
        F: FnOnce(UsbDevice, TxReceiver, Sessions) -> R,
    >(
        &mut self,
        device_id: UsbDeviceId,
        channel_id: u16,
        runtime: tokio::runtime::Handle,
        sessions: Arc<Mutex<SessionTable>>,
        tag: &str,
        f: F,
    ) -> Arc<UsbSession> {
        let mut ret = None;
        self.devices.retain(|ses| match ses.upgrade() {
            Some(ses) => {
                if ses.device_id_matches(&device_id) {
                    ret = Some(ses);
                }
                true
            }
            None => false,
        });
        if let Some(ses) = ret {
            log_trace!("rdxusb: {device_id:?} already opened on another channel!");
            let mut meta_ses = ses.meta_sessions.lock();
            meta_ses.insert(channel_id, sessions);
            drop(meta_ses);
            return ses;
        }

        log_trace!("rdxusb: create new session for {device_id:?}");
        let (send, recv) = watch::channel(None);
        let device = UsbDevice {
            device_id: device_id.clone(),
            devinfo_watch: recv,
        };
        let (tx_send, tx_recv) = tokio::sync::mpsc::channel(128);

        let mut meta_sessions = FxHashMap::default();
        meta_sessions.insert(channel_id, sessions);
        let meta_sessions = Arc::new(Mutex::new(meta_sessions));

        let ses = Arc::new(UsbSession {
            device_id,
            devinfo_sender: send,
            task_handle: runtime.spawn(f(device, tx_recv, meta_sessions.clone())),
            msg_tx: tx_send,
            tag: tag.to_string(),
            meta_sessions,
        });
        self.devices.push(Arc::downgrade(&ses));
        ses
    }

    /// Hotplug task.
    pub async fn hotplug(event_loop: Weak<Mutex<Self>>) {
        if let Ok(devices) = nusb::list_devices().await {
            let Some(a_evloop) = event_loop.upgrade() else {
                return;
            };
            let mut eloop = a_evloop.lock();
            for dev in devices {
                log_trace!("Found USB device: {dev:?}");
                if let Some(device_id) = UsbDeviceId::from_devinfo(&dev) {
                    eloop.known.insert(dev.id(), device_id);
                }
            }
        }

        let mut hotplug_watcher = nusb::watch_devices().expect("Could not start hotplug watcher!");
        log::trace!(target: "reduxfifo::usb", "Started USB hotplug watcher");
        while let Some(event) = hotplug_watcher.next().await {
            match event {
                HotplugEvent::Connected(device_info) => {
                    log::debug!(target: "reduxfifo::usb", "Device connected: {device_info:?}");
                    let Some(a_evloop) = event_loop.upgrade() else {
                        return;
                    };
                    let mut eloop = a_evloop.lock();
                    for maybe_device in &eloop.devices {
                        if let Some(dev) = maybe_device.upgrade()
                            && dev.device_id.matches_devinfo(&device_info)
                        {
                            dev.devinfo_sender.send_replace(Some(device_info.clone()));
                        }
                    }
                    // garbage collect.
                    eloop.devices.retain(|ses| ses.upgrade().is_some());
                    if let Some(device_id) = UsbDeviceId::from_devinfo(&device_info) {
                        eloop.known.insert(device_info.id(), device_id);
                    }
                }
                HotplugEvent::Disconnected(device_id) => {
                    log::debug!(target: "reduxfifo::usb", "Device disconnected: {device_id:?}");
                    let Some(a_evloop) = event_loop.upgrade() else {
                        return;
                    };
                    let mut eloop = a_evloop.lock();
                    eloop.known.remove(&device_id);
                }
            }
        }
    }

    // TODO(after-ota): go list available devices from here
}

/// usb errors
#[derive(Debug)]
pub enum UsbError {
    /// interface missing
    InterfaceMissing,
    /// nusb error
    Nusb(nusb::Error),
    /// nusb transfer error
    NusbXfer(nusb::transfer::TransferError),
    /// stdio error
    IoError(std::io::Error),
    /// wrong protocol version
    WrongProtocolVersion(u16, u16),
    /// invalid device info
    InvalidDevInfo,
}

impl From<nusb::Error> for UsbError {
    fn from(value: nusb::Error) -> Self {
        Self::Nusb(value)
    }
}

impl From<nusb::transfer::TransferError> for UsbError {
    fn from(value: nusb::transfer::TransferError) -> Self {
        Self::NusbXfer(value)
    }
}

impl From<std::io::Error> for UsbError {
    fn from(value: std::io::Error) -> Self {
        Self::IoError(value)
    }
}

impl core::error::Error for UsbError {}

impl core::fmt::Display for UsbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InterfaceMissing => write!(
                f,
                "USB device exists but does not have the requested functionality"
            ),
            Self::Nusb(error) => write!(f, "nusb error: {error}"),
            Self::NusbXfer(transfer_error) => write!(f, "nusb xfer error: {transfer_error}"),
            Self::IoError(error) => write!(f, "OS error: {error}"),
            Self::WrongProtocolVersion(major, minor) => {
                write!(f, "Wrong protocol version: {major}.{minor}")
            }
            Self::InvalidDevInfo => write!(f, "Device answered with invalid metadata"),
        }
    }
}
