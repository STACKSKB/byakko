//! Linux hidraw access to the numbered Nia87 Bluetooth vendor reports.

use std::{
    ffi::CStr,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    time::Duration,
};

use super::{
    DeviceInfo, IOC_READ, RawInfo, Result, descriptor_from_fd,
    descriptor_has_nia87_bluetooth_collection, hidraw_path, ioc,
};
use crate::nia87::bluetooth::{REPORT_ID, REPORT_PAYLOAD_BYTES, matches_vendor_collection};

const REPORT_LEN: usize = REPORT_PAYLOAD_BYTES as usize + 1;
const UNIQ_LEN: usize = 256;
const HIDIOCGRAWUNIQ: libc::c_ulong = ioc(IOC_READ, 0x08, UNIQ_LEN as u32);

pub(crate) struct BluetoothDevice {
    file: File,
}

pub(crate) fn open_bluetooth(expected: &DeviceInfo) -> Result<BluetoothDevice> {
    if !matches_vendor_collection(expected) {
        return Err("The selected HID node is not a Nia87 Bluetooth vendor collection".into());
    }
    let identity = expected
        .physical_device
        .as_deref()
        .filter(|identity| !identity.is_empty())
        .ok_or("The selected Bluetooth keyboard has no HID unique identity")?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(hidraw_path(expected)?)?;
    let fd = file.as_raw_fd();
    if !RawInfo::from_fd(fd)?.matches(expected) {
        return Err("Opened HID node does not match the selected Bluetooth keyboard".into());
    }
    // hidraw numbers may be reused. Compare the opened HID object's remote
    // identity to the one observed in sysfs during selection.
    let mut unique = [0xffu8; UNIQ_LEN];
    // SAFETY: the buffer is writable for the full size encoded in the request.
    if unsafe { libc::ioctl(fd, HIDIOCGRAWUNIQ, unique.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error().into());
    }
    if !matches_identity(identity, &unique) {
        return Err("Opened HID node has a different Bluetooth keyboard identity".into());
    }
    let descriptor = descriptor_from_fd(fd)?;
    if !descriptor_has_nia87_bluetooth_collection(&descriptor) {
        return Err("Opened HID node has an incompatible Nia87 Bluetooth report descriptor".into());
    }
    Ok(BluetoothDevice { file })
}

fn matches_identity(expected: &str, raw: &[u8]) -> bool {
    !expected.is_empty()
        && CStr::from_bytes_until_nul(raw)
            .is_ok_and(|actual| actual.to_bytes() == expected.as_bytes())
}

impl BluetoothDevice {
    pub(crate) fn write_report(&self, report: &[u8; REPORT_LEN]) -> Result<()> {
        if u32::from(report[0]) != REPORT_ID {
            return Err("Nia87 Bluetooth output requires report ID 6".into());
        }
        // A hidraw write is one interrupt report. Retrying a short write with
        // the remaining bytes would send a separate report.
        if (&self.file).write(report)? != REPORT_LEN {
            return Err("Nia87 Bluetooth interrupt write was incomplete".into());
        }
        Ok(())
    }

    pub(crate) fn read_report(&self, timeout: Duration) -> Result<Option<[u8; REPORT_LEN]>> {
        let mut descriptor = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let milliseconds = timeout.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
        // SAFETY: one live pollfd is writable throughout the synchronous call.
        let status = unsafe { libc::poll(&mut descriptor, 1, milliseconds) };
        if status < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                return Ok(None);
            }
            return Err(error.into());
        }
        if status == 0 {
            return Ok(None);
        }
        if descriptor.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err("Nia87 Bluetooth keyboard disconnected".into());
        }
        if descriptor.revents & libc::POLLIN == 0 {
            return Err("Unexpected poll event from Nia87 Bluetooth HID".into());
        }
        // hidraw truncates to the read buffer. Reserve one extra byte so a
        // too-long report can never pass the exact-length check.
        let mut buffer = [0; REPORT_LEN + 1];
        let count = match (&self.file).read(&mut buffer) {
            Ok(count) => count,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        if count == 0 {
            return Err("Nia87 Bluetooth keyboard disconnected".into());
        }
        if u32::from(buffer[0]) != REPORT_ID {
            return Ok(None);
        }
        let report = buffer[..count]
            .try_into()
            .map_err(|_| "Nia87 Bluetooth input requires an exact 66-byte report")?;
        Ok(Some(report))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::{
        fd::OwnedFd,
        unix::net::{UnixDatagram, UnixStream},
    };

    #[test]
    fn only_complete_vendor_reports_are_returned() {
        let (peer, local) = UnixDatagram::pair().unwrap();
        local.set_nonblocking(true).unwrap();
        let device = BluetoothDevice {
            file: OwnedFd::from(local).into(),
        };
        let mut report = [0; REPORT_LEN + 10];
        assert_eq!(device.read_report(Duration::ZERO).unwrap(), None);
        for id in 1..=5 {
            report[0] = id;
            peer.send(&report[..8]).unwrap();
            assert_eq!(device.read_report(Duration::ZERO).unwrap(), None);
        }
        report[0] = REPORT_ID as u8;
        report[1] = 0x55;
        for count in [1, REPORT_LEN - 1, REPORT_LEN + 1, report.len()] {
            peer.send(&report[..count]).unwrap();
            assert!(device.read_report(Duration::ZERO).is_err());
        }
        peer.send(&report[..REPORT_LEN]).unwrap();
        assert_eq!(
            device.read_report(Duration::ZERO).unwrap().unwrap(),
            report[..REPORT_LEN]
        );
    }

    #[test]
    fn output_is_a_single_report_and_disconnect_is_an_error() {
        let (peer, local) = UnixDatagram::pair().unwrap();
        peer.set_nonblocking(true).unwrap();
        let device = BluetoothDevice {
            file: OwnedFd::from(local).into(),
        };
        let mut report = [0; REPORT_LEN];
        let mut received = [0xff; REPORT_LEN + 1];
        assert!(device.write_report(&report).is_err());
        assert_eq!(
            peer.recv(&mut received).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        report[0] = REPORT_ID as u8;
        report[1] = 0x55;
        device.write_report(&report).unwrap();
        assert_eq!(peer.recv(&mut received).unwrap(), REPORT_LEN);
        assert_eq!(received[..REPORT_LEN], report);

        let (peer, local) = UnixStream::pair().unwrap();
        let device = BluetoothDevice {
            file: OwnedFd::from(local).into(),
        };
        drop(peer);
        assert!(device.read_report(Duration::ZERO).is_err());
    }

    #[test]
    fn the_opened_hid_identity_must_match_the_selected_remote() {
        let expected = "02:00:00:00:00:01";
        assert!(matches_identity(expected, b"02:00:00:00:00:01\0\xff"));
        assert!(!matches_identity(expected, b"02:00:00:00:00:02\0"));
        assert!(!matches_identity(expected, b"02:00:00:00:00:01"));
        assert!(!matches_identity(expected, b"\0"));
        assert!(!matches_identity("", b"\0"));
    }
}
