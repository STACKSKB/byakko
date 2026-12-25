//! Recognition and ordered I/O for the Nia87 Bluetooth HID vendor collection.

use crate::hid::{BluetoothDevice, Bus, DeviceInfo, HidApi, ReportMetadata, Result};
use byakko_protocol::nia87::bluetooth::{self as wire, Error, Input};
use std::time::{Duration, Instant};

pub(crate) const VENDOR_USAGE: (u16, u16) = (0xff55, 0x0202);
pub(crate) const REPORT_PAYLOAD_BYTES: u16 = (wire::REPORT_LEN - 1) as u16;
#[cfg(target_os = "linux")]
pub(crate) const REPORT_ID: u32 = wire::REPORT_ID as u32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presence {
    None,
    Keyboard,
    Nia87,
}

pub(super) fn presence(api: &HidApi) -> Presence {
    let mut found = Presence::None;
    for device in api.bluetooth_devices() {
        if matches_vendor_collection(device) {
            return Presence::Nia87;
        }
        if device.has_keyboard_collection() {
            found = Presence::Keyboard;
        }
    }
    found
}

/// The opened handle and keyboard board ID are validated separately.
pub fn matches_vendor_collection(device: &DeviceInfo) -> bool {
    if device.bus_type() != Bus::Bluetooth
        || (device.vendor_id(), device.product_id()) != (0x3151, 0x4013)
    {
        return false;
    }

    match device.reports() {
        #[cfg(target_os = "linux")]
        ReportMetadata::Descriptor(bytes) => {
            crate::hid::descriptor_has_nia87_bluetooth_collection(bytes)
        }
        ReportMetadata::Capabilities {
            input_bytes,
            output_bytes,
            feature_bytes,
        } => {
            // Windows exposes top-level usage and maximum report lengths,
            // including the report ID byte, through HIDP_CAPS.
            (device.usage_page(), device.usage()) == VENDOR_USAGE
                && (*input_bytes, *output_bytes, *feature_bytes)
                    == (REPORT_PAYLOAD_BYTES + 1, REPORT_PAYLOAD_BYTES + 1, 0)
        }
        _ => false,
    }
}

const GETTER_WAIT: Duration = Duration::from_secs(2);
// Setters have no command reply. Allow time for a negative echo on each
// report, including intermediate pages. Existing feature pacing follows.
const SETTER_WAIT: Duration = Duration::from_millis(300);
// Frames are replaceable. Listen for errors for one music sample period.
// Any late echo seen by a following send also stops the stream.
const FRAME_WAIT: Duration = Duration::from_millis(30);

pub(super) fn read(device: &BluetoothDevice, request: &[u8; 64]) -> Result<[u8; 64]> {
    device.write_report(&wire::command(request))?;
    let input = receive(GETTER_WAIT, |wait| device.read_report(wait))?.ok_or(Error::Timeout)?;
    Ok(wire::getter_reply(request, input)?.ok_or(Error::Timeout)?)
}

pub(super) fn send_setter(device: &BluetoothDevice, payload: &[u8; 64]) -> Result<()> {
    device.write_report(&wire::command(payload))?;
    let response = receive(SETTER_WAIT, |wait| device.read_report(wait))?;
    Ok(wire::setter_result(payload, response)?)
}

pub(super) fn send_frame(
    payload: &[u8; 64],
    write: impl FnOnce(&wire::Report) -> Result<()>,
    read: impl FnMut(Duration) -> Result<Option<wire::Report>>,
) -> Result<()> {
    write(&wire::host_frame(payload))?;
    let response = receive(FRAME_WAIT, read)?;
    Ok(wire::setter_result(payload, response)?)
}

// OS input can be unrelated keyboard traffic, and onboard notifications may
// arrive more than once. Neither restarts the wait or resends the command.
fn receive(
    timeout: Duration,
    mut next: impl FnMut(Duration) -> Result<Option<wire::Report>>,
) -> Result<Option<Input>> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        if let Some(report) = next(remaining)? {
            match wire::decode(&report)? {
                Input::Event(_) => continue,
                response => return Ok(Some(response)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_echo_after_an_event_or_during_a_later_frame_stops_streaming() {
        use byakko_protocol::nia87::host_lighting::Frame;
        let payload = Frame::Music([4; 32]).bluetooth();
        let mut echo = wire::host_frame(&payload);
        echo[1] = 0x88;
        let mut event = [0; wire::REPORT_LEN];
        event[..5].copy_from_slice(&[6, 0x66, 4, 6, 0]);
        let mut reports = [event, echo].into_iter();
        let mut next = |wait| {
            assert!(wait <= Duration::from_millis(30));
            Ok(reports.next())
        };
        let error = send_frame(&payload, |_| Ok(()), &mut next).unwrap_err();
        assert_eq!(error.downcast_ref::<Error>(), Some(&Error::Asleep));
        let newer = Frame::Music([5; 32]).bluetooth();
        let error = send_frame(&newer, |_| Ok(()), |_| Ok(Some(echo))).unwrap_err();
        assert_eq!(error.downcast_ref::<Error>(), Some(&Error::UnexpectedReply));
    }

    #[test]
    fn unrelated_reports_and_duplicate_events_do_not_consume_the_reply() {
        let mut event = [0; wire::REPORT_LEN];
        event[..5].copy_from_slice(&[6, 0x66, 4, 6, 0]);
        let response = wire::command(&[0x88; 64]);
        let mut inputs = [None, Some(event), Some(event), Some(response)].into_iter();
        let mut remaining = GETTER_WAIT;
        let result = receive(GETTER_WAIT, |wait| {
            assert!(wait <= remaining);
            remaining = wait;
            Ok(inputs.next().expect("did not stop at reply"))
        })
        .unwrap();
        assert_eq!(result, Some(Input::Reply([0x88; 64])));
        assert!(
            receive(Duration::ZERO, |_| panic!("expired"))
                .unwrap()
                .is_none()
        );
    }

    fn collection(reports: ReportMetadata) -> DeviceInfo {
        DeviceInfo {
            bus: Bus::Bluetooth,
            reports,
            keyboard: false,
            configuration_report: false,
            physical_device: None,
            path: c"synthetic-hid".into(),
            vid: 0x3151,
            pid: 0x4013,
            interface: -1,
            usage_page: 0xff55,
            usage: 0x0202,
            manufacturer: None,
            product: None,
            release: 0,
        }
    }

    #[test]
    fn windows_capabilities_require_exact_bus_identity_and_vendor_collection() {
        let mut device = collection(ReportMetadata::Capabilities {
            input_bytes: 66,
            output_bytes: 66,
            feature_bytes: 0,
        });
        assert!(matches_vendor_collection(&device));

        device.bus = Bus::Usb;
        assert!(!matches_vendor_collection(&device));
        device.bus = Bus::Bluetooth;
        device.pid = 0x4015;
        assert!(!matches_vendor_collection(&device));
        device.pid = 0x4013;
        device.vid = 0x1234;
        assert!(!matches_vendor_collection(&device));
        device.vid = 0x3151;
        device.usage_page = 1;
        device.usage = 6;
        assert!(!matches_vendor_collection(&device));
        (device.usage_page, device.usage) = VENDOR_USAGE;

        for (input_bytes, output_bytes, feature_bytes) in [(65, 66, 0), (66, 65, 0), (66, 66, 1)] {
            device.reports = ReportMetadata::Capabilities {
                input_bytes,
                output_bytes,
                feature_bytes,
            };
            assert!(!matches_vendor_collection(&device));
        }
        device.reports = ReportMetadata::Unavailable;
        assert!(!matches_vendor_collection(&device));
    }

    #[test]
    fn a_separate_vendor_collection_takes_priority_over_the_keyboard_hint() {
        let mut keyboard = collection(ReportMetadata::Unavailable);
        keyboard.keyboard = true;
        (keyboard.usage_page, keyboard.usage) = (1, 6);
        let mut api = HidApi {
            devices: vec![keyboard],
        };
        assert_eq!(presence(&api), Presence::Keyboard);
        api.devices.push(collection(ReportMetadata::Capabilities {
            input_bytes: 66,
            output_bytes: 66,
            feature_bytes: 0,
        }));
        assert_eq!(presence(&api), Presence::Nia87);
        api.devices.reverse();
        assert_eq!(presence(&api), Presence::Nia87);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_descriptor_requires_one_top_level_vendor_collection_with_exact_reports() {
        let keyboard = [0x05, 1, 0x09, 6, 0xa1, 1];
        let vendor = [
            0x06, 0x55, 0xff, 0x0a, 0x02, 0x02, 0xa1, 1, 0x85, 6, 0x75, 8, 0x95, 65, 0x81, 0, 0x91,
            0, 0xc0,
        ];
        let mut device = collection(ReportMetadata::Descriptor(
            [keyboard.as_slice(), &[0xc0], vendor.as_slice()].concat(),
        ));
        (device.usage_page, device.usage) = (1, 6);
        device.keyboard = true;
        assert!(matches_vendor_collection(&device));

        for (index, value) in [(4, 1), (9, 5), (11, 7), (13, 64), (15, 1), (16, 0xb1)] {
            let mut wrong = vendor;
            wrong[index] = value;
            device.reports = ReportMetadata::Descriptor(wrong.to_vec());
            assert!(!matches_vendor_collection(&device), "changed byte {index}");
        }
        for wrong in [
            [keyboard.as_slice(), vendor.as_slice(), &[0xc0]].concat(),
            [vendor.as_slice(), &vendor[..8], &[0xc0]].concat(),
            [&vendor[..18], &[0xb1, 0, 0xc0]].concat(),
            vendor[..vendor.len() - 1].to_vec(),
        ] {
            device.reports = ReportMetadata::Descriptor(wrong);
            assert!(!matches_vendor_collection(&device));
        }
    }
}
