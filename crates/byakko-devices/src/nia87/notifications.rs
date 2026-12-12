//! Selected-keyboard onboard notifications, received without feature polling.
use super::{BoundNia87Adapter, device::WriteIdentity};
use crate::hid::{self, Bus, HidApi, InputDevice, selection::same_path};
use byakko_core::contract::DeviceChange;
use byakko_protocol::nia87::{bluetooth, notifications};
use std::time::Duration;

enum Input {
    Usb(InputDevice),
    Bluetooth(hid::BluetoothDevice),
}

pub struct Listener {
    input: Input,
    identity: WriteIdentity,
}

impl Listener {
    /// Bluetooth delivers events on the same collection as command replies.
    /// USB selects the sibling input collection by its physical USB ancestor.
    /// Never infer a sibling path or choose an arbitrary matching keyboard.
    pub fn open(adapter: &BoundNia87Adapter) -> hid::Result<Self> {
        let selected = adapter.access.target.identity();
        if selected.bus == Bus::Bluetooth {
            let (_, device) = super::device::open_bluetooth(&adapter.access.target)?;
            return Ok(Self {
                input: Input::Bluetooth(device),
                identity: adapter.access.identity.clone(),
            });
        }
        if selected.bus != Bus::Usb
            || selected.vendor_id != 0x3151
            || !matches!(selected.product_id, 0x4011 | 0x4015)
            || selected.usage_page != 0xffff
            || selected.usage != 2
        {
            return Err(
                "Notification listener requires a selected Nia87 configuration collection".into(),
            );
        }
        let inventory = HidApi::new()?;
        let mut at_selected_path = inventory.device_list().filter(|device| {
            device
                .path()
                .to_str()
                .is_ok_and(|path| same_path(path, &selected.path))
        });
        let selected_device = at_selected_path
            .next()
            .ok_or("The selected keyboard is disconnected")?;
        if selected_device.identity() != *selected || at_selected_path.next().is_some() {
            return Err("The selected keyboard's notification target changed".into());
        }
        let physical = selected_device
            .physical_device
            .as_deref()
            .ok_or("Could not identify the selected keyboard's USB parent")?;
        let mut siblings = inventory.device_list().filter(|device| {
            device.bus_type() == Bus::Usb
                && device.physical_device.as_deref() == Some(physical)
                && device.vendor_id() == selected.vendor_id
                && device.product_id() == selected.product_id
                && device.interface_number() == 1
                && device.usage_page() == 0xffff
                && device.usage() == 1
        });
        let sibling = siblings
            .next()
            .ok_or("This keyboard's notification collection is unavailable")?;
        if siblings.next().is_some() {
            return Err("This keyboard has ambiguous notification collections".into());
        }
        Ok(Self {
            input: Input::Usb(InputDevice::open(sibling)?),
            identity: adapter.access.identity.clone(),
        })
    }

    /// Wait at most 100 ms, allowing the owner to stop or switch connections.
    /// This receives an outstanding input report; it does not query firmware.
    pub fn read_timeout(&mut self, timeout: Duration) -> hid::Result<Option<DeviceChange>> {
        let change = match &mut self.input {
            Input::Bluetooth(device) => match device
                .read_report(timeout)?
                .as_ref()
                .map(bluetooth::decode)
                .transpose()?
            {
                Some(bluetooth::Input::Event(change)) => change,
                _ => None,
            },
            Input::Usb(device) => device.read_timeout(timeout)?.and_then(|report| {
                let (report_id, payload) = report.split_first()?;
                notifications::decode(*report_id, payload)
            }),
        };
        if change == Some(DeviceChange::Configuration) {
            // Reset/profile changes can invalidate the active matrix before
            // the coalesced keymap observation reaches the worker.
            self.identity.invalidate();
        }
        Ok(change)
    }
}
