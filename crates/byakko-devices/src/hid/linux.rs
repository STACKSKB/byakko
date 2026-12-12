//! Linux hidraw enumeration and Nia87 configuration transport.
//!
//! ABI constants and report framing follow Linux's hidraw UAPI and hidraw
//! documentation. This is an independent implementation, not vendor code.

use std::{
    ffi::{CString, OsStr},
    fs::{self, File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::ffi::OsStrExt},
    path::{Path, PathBuf},
};

use super::{Bus, DeviceInfo, ReportMetadata, Result};
use crate::nia87::bluetooth::{REPORT_ID, REPORT_PAYLOAD_BYTES, VENDOR_USAGE};

const MAX_DESCRIPTOR: usize = 4096;
const HOST_REPORT_LEN: usize = 65;
const HIDRAW_CLASS: &str = "/sys/class/hidraw";

mod bluetooth;
mod input;
pub(crate) use bluetooth::{BluetoothDevice, open_bluetooth};
pub(crate) use input::InputDevice;

// Linux asm-generic/ioctl.h encodes direction, size, type, and number in these
// bit positions. hidraw.h defines the 'H' ioctl numbers used below.
const fn ioc(direction: u32, number: u32, size: u32) -> libc::c_ulong {
    ((direction << 30) | (size << 16) | ((b'H' as u32) << 8) | number) as libc::c_ulong
}
const IOC_READ: u32 = 2;
const IOC_WRITE: u32 = 1;
const HIDIOCGRDESCSIZE: libc::c_ulong = ioc(IOC_READ, 0x01, 4);
const HIDIOCGRDESC: libc::c_ulong = ioc(IOC_READ, 0x02, 4 + MAX_DESCRIPTOR as u32);
const HIDIOCGRAWINFO: libc::c_ulong = ioc(IOC_READ, 0x03, 8);

#[repr(C)]
struct ReportDescriptor {
    size: u32,
    value: [u8; MAX_DESCRIPTOR],
}

#[repr(C)]
#[derive(Default)]
struct RawInfo {
    bus_type: u32,
    vendor: i16,
    product: i16,
}

pub struct Device {
    file: File,
    product_id: u16,
}

impl Device {
    pub(crate) fn product_id(&self) -> u16 {
        self.product_id
    }

    pub fn send_feature_report(&self, report: &[u8]) -> Result<()> {
        if report.len() != HOST_REPORT_LEN || report[0] != 0 {
            return Err("Nia87 feature report must be 65 bytes with report ID zero".into());
        }
        let mut buffer = report.to_vec();
        let request = ioc(IOC_READ | IOC_WRITE, 0x06, buffer.len() as u32);
        // SAFETY: buffer is valid and mutable for `len` bytes. The hidraw
        // ioctl only accesses it during this synchronous call.
        let status = unsafe { libc::ioctl(self.file.as_raw_fd(), request, buffer.as_mut_ptr()) };
        if status < 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }

    pub fn get_feature_report(&self, report: &mut [u8]) -> Result<usize> {
        if report.len() != HOST_REPORT_LEN || report[0] != 0 {
            return Err("Nia87 feature report buffer must be 65 bytes with report ID zero".into());
        }
        let mut buffer = vec![0u8; report.len()];
        buffer[0] = report[0]; // requested report ID; zero for the observed Nia87.
        let request = ioc(IOC_READ | IOC_WRITE, 0x07, buffer.len() as u32);
        // SAFETY: buffer is valid and mutable for `len` bytes for the entire
        // synchronous ioctl call.
        let status = unsafe { libc::ioctl(self.file.as_raw_fd(), request, buffer.as_mut_ptr()) };
        if status < 0 {
            return Err(io::Error::last_os_error().into());
        }
        normalize_unnumbered_feature_reply(report, &buffer, status as usize)
    }

    pub fn get_report_descriptor(&self, output: &mut [u8]) -> Result<usize> {
        let descriptor = descriptor_from_fd(self.file.as_raw_fd())?;
        if output.len() < descriptor.len() {
            return Err(format!(
                "descriptor needs {} bytes, buffer has {}",
                descriptor.len(),
                output.len()
            )
            .into());
        }
        output[..descriptor.len()].copy_from_slice(&descriptor);
        Ok(descriptor.len())
    }
}

/// hidraw normally omits the report-number byte for an unnumbered feature
/// report, but some HID paths return it. Accept only the two complete shapes
/// for the descriptor-verified 64-byte Nia87 payload.
fn normalize_unnumbered_feature_reply(
    report: &mut [u8],
    buffer: &[u8],
    count: usize,
) -> Result<usize> {
    if report.len() != HOST_REPORT_LEN || buffer.len() != HOST_REPORT_LEN || count > buffer.len() {
        return Err("hidraw returned an invalid feature reply length".into());
    }
    match count {
        count if count == HOST_REPORT_LEN - 1 => {
            report[0] = 0;
            report[1..].copy_from_slice(&buffer[..count]);
        }
        HOST_REPORT_LEN if buffer[0] == 0 => report.copy_from_slice(buffer),
        _ => return Err("hidraw returned an incompatible unnumbered feature reply".into()),
    }
    Ok(HOST_REPORT_LEN)
}

// Linux input.h bus numbers, shared by HID_ID and HIDIOCGRAWINFO.
fn bus_type(number: u32) -> Bus {
    match number {
        0x03 => Bus::Usb,
        0x05 => Bus::Bluetooth,
        _ => Bus::Other,
    }
}

fn verify_usb_node(file: &File, expected: &DeviceInfo, path: &Path) -> Result<()> {
    if !RawInfo::from_fd(file.as_raw_fd())?.matches_usb(expected) {
        return Err("Opened HID node does not match the selected USB keyboard".into());
    }
    // A hidraw number can be reused between inventory and open.
    if let Some(parent) = &expected.physical_device {
        let node = path.file_name().ok_or("Missing hidraw node name")?;
        let actual = fs::canonicalize(Path::new(HIDRAW_CLASS).join(node).join("device"))?;
        if usb_device(&actual) != Some(Path::new(parent)) {
            return Err("The selected keyboard's USB parent changed".into());
        }
    }
    Ok(())
}

impl RawInfo {
    fn from_fd(fd: libc::c_int) -> Result<Self> {
        let mut info = Self::default();
        // SAFETY: RawInfo has the UAPI layout and is writable during the ioctl.
        if unsafe { libc::ioctl(fd, HIDIOCGRAWINFO, &mut info) } < 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(info)
    }

    fn matches(&self, expected: &DeviceInfo) -> bool {
        bus_type(self.bus_type) == expected.bus
            && self.vendor as u16 == expected.vid
            && self.product as u16 == expected.pid
    }

    fn matches_usb(&self, expected: &DeviceInfo) -> bool {
        expected.bus == Bus::Usb
            && self.matches(expected)
            && expected.vid == 0x3151
            && matches!(expected.pid, 0x4011 | 0x4015)
    }
}

fn hidraw_path(expected: &DeviceInfo) -> Result<&Path> {
    let path = Path::new(OsStr::from_bytes(expected.path().to_bytes()));
    if path.parent() != Some(Path::new("/dev"))
        || !path
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(valid_hidraw_name)
    {
        return Err("path must be a /dev/hidrawN node".into());
    }
    Ok(path)
}

pub fn open(expected: &DeviceInfo) -> Result<Device> {
    let path = hidraw_path(expected)?;
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    verify_usb_node(&file, expected, path)?;
    let descriptor = descriptor_from_fd(file.as_raw_fd())?;
    let parsed = parse_descriptor(&descriptor).ok_or("Malformed HID report descriptor")?;
    if !parsed.target {
        return Err("hidraw node lacks the Nia87 vendor application collection".into());
    }
    if !parsed.configuration_report() {
        return Err("Nia87 collection must have one unnumbered 64-byte feature report".into());
    }
    Ok(Device {
        file,
        product_id: expected.pid,
    })
}

pub fn enumerate() -> Result<Vec<DeviceInfo>> {
    enumerate_in(Path::new(HIDRAW_CLASS))
}

fn enumerate_in(class: &Path) -> Result<Vec<DeviceInfo>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(class)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !valid_hidraw_name(name_str) {
            continue;
        }
        let sys_device = entry.path().join("device");
        let Ok(uevent) = fs::read_to_string(sys_device.join("uevent")) else {
            continue;
        };
        let Some((bus, vid, pid)) = hid_id(&uevent) else {
            continue;
        };
        let descriptor = fs::read(sys_device.join("report_descriptor"))
            .ok()
            .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_DESCRIPTOR);
        let parsed = descriptor.as_deref().and_then(parse_descriptor);
        // A Bluetooth radio may itself be USB. Its interface, strings and
        // physical parent describe the radio, not the remote keyboard.
        let usb = (bus == Bus::Usb).then(|| fs::canonicalize(&sys_device).unwrap_or(sys_device));
        let interface = usb
            .as_ref()
            .and_then(|path| ancestor_hex(path, "bInterfaceNumber"))
            .map_or(-1, i32::from);
        let release = usb
            .as_ref()
            .and_then(|path| ancestor_hex(path, "bcdDevice"))
            .unwrap_or(0);
        let manufacturer = usb
            .as_ref()
            .and_then(|path| ancestor_string(path, "manufacturer"));
        let product = usb
            .as_ref()
            .and_then(|path| ancestor_string(path, "product"))
            .or_else(|| {
                uevent
                    .lines()
                    .find_map(|line| line.strip_prefix("HID_NAME=").map(str::to_owned))
            });
        let dev_path = PathBuf::from("/dev").join(name);
        let path = CString::new(dev_path.as_os_str().as_bytes())?;
        found.push(DeviceInfo {
            bus,
            keyboard: parsed.is_some_and(|info| info.keyboard),
            configuration_report: parsed.is_some_and(|info| info.configuration_report()),
            reports: descriptor.map_or(ReportMetadata::Unavailable, ReportMetadata::Descriptor),
            physical_device: match bus {
                Bus::Usb => usb
                    .as_deref()
                    .and_then(usb_device)
                    .map(|path| path.to_string_lossy().into_owned()),
                Bus::Bluetooth => uevent
                    .lines()
                    .find_map(|line| line.strip_prefix("HID_UNIQ="))
                    .filter(|identity| !identity.is_empty())
                    .map(str::to_owned),
                Bus::Other => None,
            },
            path,
            vid,
            pid,
            interface,
            usage_page: parsed
                .and_then(|parsed| parsed.application_usage)
                .map_or(0, |usage| usage.0),
            usage: parsed
                .and_then(|parsed| parsed.application_usage)
                .map_or(0, |usage| usage.1),
            manufacturer,
            product,
            release,
        });
    }
    found.sort_by(|left, right| left.path.as_bytes().cmp(right.path.as_bytes()));
    Ok(found)
}

fn usb_device(path: &Path) -> Option<&Path> {
    path.ancestors().find(|ancestor| {
        ancestor.join("idVendor").is_file() && ancestor.join("idProduct").is_file()
    })
}

fn valid_hidraw_name(name: &str) -> bool {
    name.strip_prefix("hidraw").is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn hid_id(uevent: &str) -> Option<(Bus, u16, u16)> {
    let id = uevent
        .lines()
        .find_map(|line| line.strip_prefix("HID_ID="))?;
    let mut parts = id.split(':');
    let bus = u16::from_str_radix(parts.next()?, 16).ok()?;
    let vendor = u32::from_str_radix(parts.next()?, 16).ok()?;
    let product = u32::from_str_radix(parts.next()?, 16).ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((
        bus_type(bus.into()),
        u16::try_from(vendor).ok()?,
        u16::try_from(product).ok()?,
    ))
}

fn ancestor_string(path: &Path, name: &str) -> Option<String> {
    path.ancestors().find_map(|dir| {
        fs::read_to_string(dir.join(name)).ok().and_then(|text| {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        })
    })
}

fn ancestor_hex(path: &Path, name: &str) -> Option<u16> {
    ancestor_string(path, name).and_then(|text| {
        if let Some((major, minor)) = text.split_once('.') {
            let major = u16::from_str_radix(major, 16).ok()?;
            let minor = u16::from_str_radix(minor, 16).ok()?;
            (major <= 0xff && minor <= 0xff).then_some((major << 8) | minor)
        } else {
            u16::from_str_radix(text.trim_start_matches("0x"), 16).ok()
        }
    })
}

fn descriptor_from_fd(fd: libc::c_int) -> Result<Vec<u8>> {
    let mut size: libc::c_int = 0;
    // SAFETY: size is a writable C int for the synchronous ioctl call.
    let status = unsafe { libc::ioctl(fd, HIDIOCGRDESCSIZE, &mut size) };
    if status < 0 {
        return Err(io::Error::last_os_error().into());
    }
    if size <= 0 || size as usize >= MAX_DESCRIPTOR {
        return Err(format!("unsupported HID descriptor size {size}").into());
    }
    let mut descriptor = Box::new(ReportDescriptor {
        size: size as u32,
        value: [0; MAX_DESCRIPTOR],
    });
    // SAFETY: descriptor has the hidraw_report_descriptor UAPI layout and
    // its size field bounds writes to its 4096-byte value buffer.
    let status = unsafe { libc::ioctl(fd, HIDIOCGRDESC, descriptor.as_mut()) };
    if status < 0 {
        return Err(io::Error::last_os_error().into());
    }
    let actual = descriptor.size as usize;
    if actual == 0 || actual > MAX_DESCRIPTOR {
        return Err("hidraw returned an invalid descriptor size".into());
    }
    Ok(descriptor.value[..actual].to_vec())
}

#[derive(Clone, Copy, Debug)]
struct DescriptorInfo {
    keyboard: bool,
    notification_input_valid: bool,
    nia87_bluetooth_collection: bool,
    target: bool,
    target_feature_shape_valid: bool,
    target_feature_count: usize,
    application_usage: Option<(u16, u16)>,
}

impl DescriptorInfo {
    fn configuration_report(self) -> bool {
        self.target && self.target_feature_count == 1 && self.target_feature_shape_valid
    }
}

#[derive(Clone, Copy)]
struct GlobalState {
    usage_page: u32,
    report_size: Option<u32>,
    report_count: Option<u32>,
    report_id: Option<u32>,
}

pub(crate) fn descriptor_has_nia87_bluetooth_collection(bytes: &[u8]) -> bool {
    parse_descriptor(bytes).is_some_and(|info| info.nia87_bluetooth_collection)
}

/// Parse HID items and inspect only top-level Application Collections. Usage
/// values inside nested collections or ordinary feature fields cannot qualify.
fn parse_descriptor(bytes: &[u8]) -> Option<DescriptorInfo> {
    let mut position = 0;
    let mut usage_page = 0u32;
    let mut global_stack: Vec<GlobalState> = Vec::new();
    let mut local_usage = None;
    let mut local_minimum = None;
    let mut depth = 0usize;
    let mut keyboard = false;
    let mut target = false;
    let mut target_collection_depth = None;
    let mut notification_collection_depth = None;
    let mut notification_input_count = 0;
    let mut notification_input_valid = true;
    let mut bluetooth_collection_depth = None;
    let mut bluetooth_collection_count = 0;
    let mut bluetooth_input_count = 0;
    let mut bluetooth_output_count = 0;
    let mut bluetooth_shape_valid = true;
    let mut report_size = None;
    let mut report_count = None;
    let mut report_id = None;
    let mut target_feature_shape_valid = true;
    let mut target_feature_count = 0;
    let mut application_usage = None;
    while position < bytes.len() {
        let prefix = bytes[position];
        position += 1;
        if prefix == 0xfe {
            if position + 2 > bytes.len() {
                return None;
            }
            let length = bytes[position] as usize;
            position += 2; // size and long-item tag
            position = position.checked_add(length)?;
            if position > bytes.len() {
                return None;
            }
            continue;
        }
        let size = match prefix & 3 {
            3 => 4,
            value => value as usize,
        };
        let end = position.checked_add(size)?;
        let data = bytes.get(position..end)?;
        position = end;
        let value = data.iter().enumerate().fold(0u32, |value, (shift, byte)| {
            value | (u32::from(*byte) << (shift * 8))
        });
        let item_type = (prefix >> 2) & 3;
        let tag = prefix >> 4;
        // The kernel groups fields by report type and ID across the map.
        // Fields outside the vendor application would alter the framing.
        if item_type == 0
            && matches!(tag, 8 | 9)
            && report_id == Some(REPORT_ID)
            && bluetooth_collection_depth.is_none()
        {
            bluetooth_shape_valid = false;
        }
        match (item_type, tag) {
            (1, 0) => usage_page = value,         // Global: Usage Page
            (1, 7) => report_size = Some(value),  // Global: Report Size
            (1, 8) => report_id = Some(value),    // Global: Report ID
            (1, 9) => report_count = Some(value), // Global: Report Count
            (1, 10) => global_stack.push(GlobalState {
                usage_page,
                report_size,
                report_count,
                report_id,
            }),
            (1, 11) => {
                let state = global_stack.pop()?;
                usage_page = state.usage_page;
                report_size = state.report_size;
                report_count = state.report_count;
                report_id = state.report_id;
            }
            (2, 0) => {
                local_usage.get_or_insert(full_usage(usage_page, value, size));
            }
            (2, 1) => local_minimum = Some(full_usage(usage_page, value, size)),
            (0, 10) => {
                // Main: Collection
                let usage = local_usage.or(local_minimum);
                if depth == 0
                    && value == 1
                    && let Some(usage) = usage
                {
                    let page = (usage >> 16) as u16;
                    let usage = usage as u16;
                    keyboard |= (page, usage) == (1, 6);
                    if (page, usage) == VENDOR_USAGE {
                        bluetooth_collection_depth = Some(depth + 1);
                        bluetooth_collection_count += 1;
                    }
                    if page == 0xffff && usage == 2 {
                        target = true;
                        target_collection_depth = Some(depth + 1);
                        // Keep the Nia collection discoverable even if a
                        // descriptor has another application collection first.
                        application_usage = Some((page, usage));
                    } else if page == 0xffff && usage == 1 {
                        notification_collection_depth = Some(depth + 1);
                        if !target {
                            application_usage = Some((page, usage));
                        }
                    } else if application_usage.is_none() {
                        application_usage = Some((page, usage));
                    }
                }
                depth += 1;
                local_usage = None;
                local_minimum = None;
            }
            (0, 11)
                if target_collection_depth.is_some_and(|target_depth| depth >= target_depth) =>
            {
                // Main: Feature. The observed Nia87 collection has one
                // unnumbered 64-byte feature payload (8 bits × 64 fields).
                target_feature_count += 1;
                target_feature_shape_valid &=
                    report_size == Some(8) && report_count == Some(64) && report_id.is_none();
                local_usage = None;
                local_minimum = None;
            }
            (0, 8)
                if notification_collection_depth
                    .is_some_and(|event_depth| depth >= event_depth) =>
            {
                notification_input_count += 1;
                notification_input_valid &=
                    report_size == Some(8) && report_count == Some(3) && report_id == Some(5);
                local_usage = None;
                local_minimum = None;
            }
            (0, tag @ (8 | 9 | 11)) if bluetooth_collection_depth.is_some() => {
                match tag {
                    8 => bluetooth_input_count += 1,
                    9 => bluetooth_output_count += 1,
                    _ => bluetooth_shape_valid = false, // Main: Feature
                }
                bluetooth_shape_valid &= value & 1 == 0 // HID Data item
                    && report_id == Some(REPORT_ID)
                    && report_size == Some(8)
                    && report_count == Some(u32::from(REPORT_PAYLOAD_BYTES));
                local_usage = None;
                local_minimum = None;
            }
            (0, 12) => {
                // Main: End Collection
                if depth == 0 {
                    return None;
                }
                if target_collection_depth == Some(depth) {
                    target_collection_depth = None;
                }
                if notification_collection_depth == Some(depth) {
                    notification_collection_depth = None;
                }
                if bluetooth_collection_depth == Some(depth) {
                    bluetooth_collection_depth = None;
                }
                depth -= 1;
                local_usage = None;
                local_minimum = None;
            }
            (0, _) => {
                local_usage = None;
                local_minimum = None;
            }
            _ => {}
        }
    }
    (depth == 0 && global_stack.is_empty()).then_some(DescriptorInfo {
        keyboard,
        notification_input_valid: notification_input_valid && notification_input_count == 1,
        nia87_bluetooth_collection: bluetooth_shape_valid
            && (
                bluetooth_collection_count,
                bluetooth_input_count,
                bluetooth_output_count,
            ) == (1, 1, 1),
        target,
        target_feature_shape_valid,
        target_feature_count,
        application_usage,
    })
}

fn full_usage(page: u32, value: u32, size: usize) -> u32 {
    if size == 4 {
        value
    } else {
        ((page & 0xffff) << 16) | value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_descriptor_requires_actual_report_five_three_byte_payload() {
        let observed = [
            0x06, 0xff, 0xff, 0x09, 0x01, 0xa1, 0x01, 0x85, 0x05, 0x75, 0x08, 0x95, 0x03, 0x81,
            0x02, 0xc0,
        ];
        let parsed = parse_descriptor(&observed).unwrap();
        assert!(parsed.notification_input_valid);
        assert_eq!(parsed.application_usage, Some((0xffff, 1)));
        for (index, value) in [(8, 4), (10, 7), (12, 64), (4, 2)] {
            let mut wrong = observed;
            wrong[index] = value;
            assert!(!parse_descriptor(&wrong).unwrap().notification_input_valid);
        }
        assert!(parse_descriptor(&observed[..observed.len() - 1]).is_none());
    }

    #[test]
    fn feature_reply_accepts_only_complete_unnumbered_shapes() {
        let mut payload = [0u8; HOST_REPORT_LEN];
        payload[..HOST_REPORT_LEN - 1]
            .iter_mut()
            .enumerate()
            .for_each(|(index, byte)| *byte = index as u8);
        let mut report = [0xff; HOST_REPORT_LEN];
        assert_eq!(
            normalize_unnumbered_feature_reply(&mut report, &payload, HOST_REPORT_LEN - 1).unwrap(),
            HOST_REPORT_LEN
        );
        assert_eq!(report[0], 0);
        assert_eq!(&report[1..], &payload[..HOST_REPORT_LEN - 1]);

        let mut numbered = [0u8; HOST_REPORT_LEN];
        numbered[1..].copy_from_slice(&payload[..HOST_REPORT_LEN - 1]);
        assert_eq!(
            normalize_unnumbered_feature_reply(&mut report, &numbered, HOST_REPORT_LEN).unwrap(),
            HOST_REPORT_LEN
        );
        assert_eq!(report, numbered);

        numbered[0] = 1;
        assert!(
            normalize_unnumbered_feature_reply(&mut report, &numbered, HOST_REPORT_LEN).is_err()
        );
        assert!(normalize_unnumbered_feature_reply(&mut report, &payload, 63).is_err());
        assert!(
            normalize_unnumbered_feature_reply(&mut report, &payload, HOST_REPORT_LEN + 1).is_err()
        );
    }

    #[test]
    fn observed_nia87_descriptor_is_top_level_vendor_usage() {
        let descriptor = [
            0x06, 0xff, 0xff, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x02, 0x15, 0x80, 0x25, 0x7f, 0x75,
            0x08, 0x95, 0x40, 0xb1, 0x02, 0xc0,
        ];
        let mut linux_order = descriptor;
        linux_order[13..17].copy_from_slice(&[0x95, 0x40, 0x75, 0x08]);
        for bytes in [descriptor, linux_order] {
            let parsed = parse_descriptor(&bytes).unwrap();
            assert!(parsed.target);
            assert_eq!(parsed.target_feature_count, 1);
            assert!(parsed.target_feature_shape_valid);
        }
    }

    #[test]
    fn nia_target_rejects_incompatible_feature_report_shapes() {
        let prefix = [0x06, 0xff, 0xff, 0x09, 0x02, 0xa1, 0x01];
        let suffix = [0xb1, 0x02, 0xc0];
        let wrong_size = [0x75, 0x07, 0x95, 0x40];
        let wrong_count = [0x75, 0x08, 0x95, 0x3f];
        let numbered = [0x85, 0x01, 0x75, 0x08, 0x95, 0x40];

        for globals in [
            wrong_size.as_slice(),
            wrong_count.as_slice(),
            numbered.as_slice(),
        ] {
            let descriptor = [prefix.as_slice(), globals, suffix.as_slice()].concat();
            let parsed = parse_descriptor(&descriptor).unwrap();
            assert!(parsed.target);
            assert_eq!(parsed.target_feature_count, 1);
            assert!(!parsed.target_feature_shape_valid);
        }
    }

    #[test]
    fn incompatible_feature_shape_in_other_collection_does_not_reject_target() {
        let descriptor = [
            // An unrelated application with an incompatible feature report.
            0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x75, 0x07, 0x95, 0x01, 0xb1, 0x02, 0xc0,
            // The observed Nia87 application and its 64-byte feature payload.
            0x06, 0xff, 0xff, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x02, 0x15, 0x80, 0x25, 0x7f, 0x75,
            0x08, 0x95, 0x40, 0xb1, 0x02, 0xc0,
        ];
        let parsed = parse_descriptor(&descriptor).unwrap();
        assert!(parsed.target);
        assert_eq!(parsed.target_feature_count, 1);
        assert!(parsed.target_feature_shape_valid);
    }

    #[test]
    fn unrelated_numbered_collection_does_not_number_target_feature_report() {
        let descriptor = [
            // Save the unnumbered globals while describing another collection.
            0xa4, 0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x85, 0x01, 0x75, 0x08, 0x95, 0x01, 0xb1,
            0x02, 0xc0, 0xb4,
            // The observed unnumbered Nia87 application and feature payload.
            0x06, 0xff, 0xff, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x02, 0x15, 0x80, 0x25, 0x7f, 0x75,
            0x08, 0x95, 0x40, 0xb1, 0x02, 0xc0,
        ];
        let parsed = parse_descriptor(&descriptor).unwrap();
        assert!(parsed.target);
        assert!(parsed.target_feature_shape_valid);
        assert_eq!(parsed.target_feature_count, 1);
    }

    #[test]
    fn nested_or_plain_vendor_usage_does_not_select_collection() {
        let nested = [
            0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x06, 0xff, 0xff, 0x09, 0x02, 0xa1, 0x01, 0xc0,
            0xc0,
        ];
        let plain = [0x06, 0xff, 0xff, 0x09, 0x02, 0xb1, 0x02];
        assert!(!parse_descriptor(&nested).unwrap().target);
        assert!(!parse_descriptor(&plain).unwrap().target);
    }

    #[test]
    fn parser_reports_non_nia_top_level_application_usages() {
        let keyboard = [0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0xc0];
        let parsed = parse_descriptor(&keyboard).unwrap();
        assert_eq!(parsed.application_usage, Some((0x0001, 0x0006)));
        assert!(!parsed.target);

        let consumer = [0x05, 0x0c, 0x09, 0x01, 0xa1, 0x01, 0xc0];
        let parsed = parse_descriptor(&consumer).unwrap();
        assert_eq!(parsed.application_usage, Some((0x000c, 0x0001)));
        assert!(!parsed.target);
    }

    #[test]
    fn nia_target_usage_is_preferred_if_another_application_comes_first() {
        let mixed = [
            0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0xc0, 0x06, 0xff, 0xff, 0x09, 0x02, 0xa1, 0x01,
            0xc0,
        ];
        let parsed = parse_descriptor(&mixed).unwrap();
        assert!(parsed.target);
        assert_eq!(parsed.application_usage, Some((0xffff, 0x0002)));
    }

    #[test]
    fn parser_tracks_global_stack_and_rejects_truncation() {
        let pushed = [
            0x06, 0xff, 0xff, 0xa4, 0x05, 0x01, 0xb4, 0x09, 0x02, 0xa1, 0x01, 0xc0,
        ];
        assert!(parse_descriptor(&pushed).unwrap().target);
        assert!(parse_descriptor(&pushed[..pushed.len() - 1]).is_none());
        assert!(parse_descriptor(&[0x06, 0xff]).is_none());
    }

    #[test]
    fn parses_sysfs_identity_and_device_node_names() {
        assert_eq!(
            hid_id("HID_ID=0003:00003151:00004015\n"),
            Some((Bus::Usb, 0x3151, 0x4015))
        );
        assert_eq!(
            hid_id("HID_ID=0005:00003151:00004015\n"),
            Some((Bus::Bluetooth, 0x3151, 0x4015))
        );
        assert_eq!(
            hid_id("HID_ID=0006:00003151:00004015\n"),
            Some((Bus::Other, 0x3151, 0x4015))
        );
        assert!(hid_id("HID_ID=bad-bus:00003151:00004015").is_none());
        assert!(hid_id("HID_ID=0003:00003151:00004015:extra").is_none());
        assert!(valid_hidraw_name("hidraw17"));
        assert!(!valid_hidraw_name("hidraw"));
        assert!(!valid_hidraw_name("hidraw2-other"));
    }

    #[test]
    fn observed_bluetooth_map_reserves_report_six_for_the_vendor_collection() {
        // The Linux report map exposes keyboard, consumer, system, mouse and
        // vendor applications together on the same hidraw node.
        let mut descriptor = [
            0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x85, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7,
            0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08,
            0x81, 0x03, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02,
            0x95, 0x01, 0x75, 0x03, 0x91, 0x03, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26, 0xff,
            0x00, 0x05, 0x07, 0x19, 0x00, 0x29, 0xff, 0x81, 0x00, 0xc0, 0x05, 0x0c, 0x09, 0x01,
            0xa1, 0x01, 0x85, 0x02, 0x15, 0x00, 0x26, 0x80, 0x03, 0x19, 0x00, 0x2a, 0x80, 0x03,
            0x75, 0x10, 0x95, 0x01, 0x81, 0x00, 0xc0, 0x05, 0x01, 0x09, 0x80, 0xa1, 0x01, 0x85,
            0x03, 0x19, 0x81, 0x29, 0x83, 0x15, 0x01, 0x25, 0x03, 0x95, 0x01, 0x75, 0x02, 0x81,
            0x60, 0x95, 0x01, 0x75, 0x06, 0x81, 0x03, 0xc0, 0x05, 0x01, 0x09, 0x06, 0xa1, 0x01,
            0x85, 0x04, 0x05, 0x07, 0x19, 0x00, 0x29, 0x77, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01,
            0x95, 0x78, 0x81, 0x02, 0xc0, 0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x85, 0x05, 0x09,
            0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01, 0x95,
            0x05, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x03, 0x81, 0x01, 0x05, 0x01, 0x09,
            0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x03, 0x81,
            0x06, 0xc0, 0xc0, 0x06, 0x55, 0xff, 0x0a, 0x02, 0x02, 0xa1, 0x01, 0x85, 0x06, 0x75,
            0x08, 0x95, 0x41, 0x15, 0x00, 0x26, 0xff, 0x00, 0x09, 0x02, 0x81, 0x00, 0x09, 0x02,
            0x91, 0x00, 0xc0,
        ];
        assert!(descriptor_has_nia87_bluetooth_collection(&descriptor));
        descriptor[7] = REPORT_ID as u8;
        assert!(!descriptor_has_nia87_bluetooth_collection(&descriptor));
    }

    #[test]
    fn bluetooth_keyboard_does_not_inherit_usb_radio_metadata() {
        let root = std::env::temp_dir().join(format!("byakko-hid-bus-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let device = root.join("hidraw7/device");
        fs::create_dir_all(&device).unwrap();
        for (key, value) in [
            ("bInterfaceNumber", "02"),
            ("idVendor", "1234"),
            ("idProduct", "5678"),
            ("product", "USB radio"),
            ("manufacturer", "Radio maker"),
            ("bcdDevice", "1234"),
        ] {
            fs::write(root.join(key), value).unwrap();
        }
        fs::write(
            device.join("uevent"),
            "HID_ID=0005:00003151:00004015\nHID_NAME=Keyboard\nHID_UNIQ=02:00:00:00:00:01\n",
        )
        .unwrap();
        // A single Linux HID node can carry both a keyboard and a vendor collection.
        let map = [
            0x05, 1, 0x09, 6, 0xa1, 1, 0xc0, 0x06, 0xff, 0xff, 0x09, 2, 0xa1, 1, 0x75, 8, 0x95, 64,
            0xb1, 2, 0xc0,
        ];
        fs::write(device.join("report_descriptor"), map).unwrap();
        let mut devices = enumerate_in(&root).unwrap();
        fs::write(
            device.join("uevent"),
            "HID_ID=0005:00003151:00004015\nHID_NAME=Keyboard\nHID_UNIQ=\n",
        )
        .unwrap();
        let without_uniq = enumerate_in(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(without_uniq[0].physical_device, None);
        let mut info = devices.pop().unwrap();
        assert_eq!(info.bus_type(), Bus::Bluetooth);
        assert!(info.has_keyboard_collection());
        assert_eq!((info.usage_page(), info.usage()), (0xffff, 2));
        assert_eq!(info.product_string(), Some("Keyboard"));
        assert_eq!(info.manufacturer_string(), None);
        assert_eq!(info.interface_number(), -1);
        assert_eq!(info.release_number(), 0);
        assert_eq!(info.physical_device.as_deref(), Some("02:00:00:00:00:01"));
        assert!(matches!(info.reports(), ReportMetadata::Descriptor(bytes) if bytes == &map));

        let mut opened = RawInfo {
            bus_type: 5,
            vendor: 0x3151,
            product: 0x4015,
        };
        assert!(!opened.matches_usb(&info));
        assert!(opened.matches(&info));
        // The path and VID/PID still match, but the opened fd changed buses.
        info.bus = Bus::Usb;
        assert!(!opened.matches_usb(&info));
        assert!(!opened.matches(&info));
        opened.bus_type = 3;
        assert!(opened.matches_usb(&info));
    }
}
