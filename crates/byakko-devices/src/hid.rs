//! Native HID collection inventory and the currently Nia87-guarded feature transport.
//! Inventory is device-neutral; opening a report handle still verifies the
//! supported Nia87 collection before any feature report can be sent.

use std::ffi::{CStr, CString};

pub mod selection;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[cfg(any(windows, test))]
#[path = "hid/windows/ancestry.rs"]
mod ancestry;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as backend;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as backend;
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
compile_error!("The original HID backend currently supports Windows and Linux only");

pub use backend::Device as HidDevice;
pub(crate) use backend::{BluetoothDevice, InputDevice};
#[cfg(target_os = "linux")]
pub(crate) use linux::descriptor_has_nia87_bluetooth_collection;

/// The host bus is independent of any radio behind a USB receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Bus {
    Usb,
    Bluetooth,
    Other,
}

/// Read-only report metadata supplied by the OS. Windows exposes collection
/// capabilities while Linux exposes the device's complete HID report map.
pub enum ReportMetadata {
    Descriptor(Vec<u8>),
    Capabilities {
        input_bytes: u16,
        output_bytes: u16,
        feature_bytes: u16,
    },
    Unavailable,
}

pub struct DeviceInfo {
    pub(crate) bus: Bus,
    pub(crate) reports: ReportMetadata,
    pub(crate) keyboard: bool,
    pub(crate) configuration_report: bool,
    pub(crate) physical_device: Option<String>,
    pub(crate) path: CString,
    pub(crate) vid: u16,
    pub(crate) pid: u16,
    pub(crate) interface: i32,
    pub(crate) usage_page: u16,
    pub(crate) usage: u16,
    pub(crate) manufacturer: Option<String>,
    pub(crate) product: Option<String>,
    pub(crate) release: u16,
}

impl DeviceInfo {
    pub fn identity(&self) -> selection::Identity {
        selection::Identity {
            bus: self.bus,
            path: self.path.to_string_lossy().into_owned(),
            physical_device: self.physical_device.clone(),
            vendor_id: self.vid,
            product_id: self.pid,
            interface: self.interface,
            usage_page: self.usage_page,
            usage: self.usage,
        }
    }

    pub fn path(&self) -> &CStr {
        &self.path
    }
    pub fn vendor_id(&self) -> u16 {
        self.vid
    }
    pub fn product_id(&self) -> u16 {
        self.pid
    }
    pub fn interface_number(&self) -> i32 {
        self.interface
    }
    pub fn usage_page(&self) -> u16 {
        self.usage_page
    }
    pub fn usage(&self) -> u16 {
        self.usage
    }
    pub fn manufacturer_string(&self) -> Option<&str> {
        self.manufacturer.as_deref()
    }
    pub fn product_string(&self) -> Option<&str> {
        self.product.as_deref()
    }
    pub fn release_number(&self) -> u16 {
        self.release
    }
    pub fn bus_type(&self) -> Bus {
        self.bus
    }
    pub fn reports(&self) -> &ReportMetadata {
        &self.reports
    }
    pub fn has_keyboard_collection(&self) -> bool {
        self.keyboard
    }
}

pub struct HidApi {
    pub(crate) devices: Vec<DeviceInfo>,
}

impl HidApi {
    pub fn new() -> Result<Self> {
        Ok(Self {
            devices: backend::enumerate()?,
        })
    }
    pub fn device_list(&self) -> std::slice::Iter<'_, DeviceInfo> {
        self.devices.iter()
    }
    pub fn bluetooth_devices(&self) -> impl Iterator<Item = &DeviceInfo> {
        self.device_list()
            .filter(|device| device.bus_type() == Bus::Bluetooth)
    }
    pub(crate) fn open_bluetooth_path(&self, path: &CStr) -> Result<BluetoothDevice> {
        let mut matches = self.device_list().filter(|device| device.path() == path);
        let device = matches
            .next()
            .ok_or("Bluetooth HID path is absent from this inventory")?;
        if matches.next().is_some() || device.bus != Bus::Bluetooth {
            return Err("Nia87 Bluetooth requires a unique Bluetooth HID path".into());
        }
        backend::open_bluetooth(device)
    }
    /// Open only the validated Nia87 configuration collection. A generic
    /// inventory entry alone never grants feature-report access.
    pub fn open_path(&self, path: &CStr) -> Result<HidDevice> {
        let mut matches = self.device_list().filter(|device| device.path() == path);
        let device = matches
            .next()
            .ok_or("HID path is absent from this inventory")?;
        if matches.next().is_some() || device.bus != Bus::Usb {
            return Err("Nia87 configuration requires a unique USB HID path".into());
        }
        backend::open(device)
    }
}
