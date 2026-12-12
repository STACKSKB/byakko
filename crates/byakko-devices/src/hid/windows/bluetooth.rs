//! Overlapped input and output reports on the selected Bluetooth vendor collection.

use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::{
    Devices::{
        DeviceAndDriverInstallation::{
            SP_DEVICE_INTERFACE_DATA, SP_DEVINFO_DATA, SetupDiCreateDeviceInfoList,
            SetupDiDeleteDeviceInterfaceData, SetupDiGetDeviceInterfaceDetailW,
            SetupDiOpenDeviceInterfaceW,
        },
        HumanInterfaceDevice::{
            HIDP_STATUS_SUCCESS, HidP_InitializeReportForID, HidP_Input, HidP_Output,
        },
    },
    Foundation::{
        ERROR_INSUFFICIENT_BUFFER, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED, GENERIC_READ,
        GENERIC_WRITE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        ReadFile, WriteFile,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Threading::{CreateEventW, WaitForSingleObject},
    },
};

use super::{
    Bus, DeviceInfo, InfoSet, Result, attributes, collection_reports, error, transport, wide_path,
};
use crate::nia87::bluetooth::matches_vendor_collection;
use byakko_protocol::nia87::bluetooth::{REPORT_ID, REPORT_LEN as REPORT_BYTES};

const WRITE_TIMEOUT: Duration = Duration::from_secs(1);

pub(crate) struct BluetoothDevice(OwnedHandle);

pub(crate) fn open_bluetooth(expected: &DeviceInfo) -> Result<BluetoothDevice> {
    if !matches_vendor_collection(expected) {
        return Err("Selected HID collection is incompatible with Nia87 Bluetooth reports".into());
    }
    let path = wide_path(expected.path())?;
    // SAFETY: the path is NUL-terminated, and the other arguments are constants
    // or null optional pointers.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(error("Could not open the Nia87 Bluetooth HID collection"));
    }
    // SAFETY: the successful CreateFileW call returned an owned handle.
    let device = BluetoothDevice(unsafe { OwnedHandle::from_raw_handle(handle) });
    let bus = collection_bus(&path)?;
    let attr = attributes(handle)?;
    let (caps, preparsed) = collection_reports(handle)?;
    if bus != Bus::Bluetooth
        || (attr.VendorID, attr.ProductID) != (expected.vid, expected.pid)
        || (caps.UsagePage, caps.Usage) != (expected.usage_page, expected.usage)
        || (
            caps.InputReportByteLength as usize,
            caps.OutputReportByteLength as usize,
            caps.FeatureReportByteLength,
        ) != (REPORT_BYTES, REPORT_BYTES, 0)
    {
        return Err(
            "Opened HID collection does not match the selected Nia87 Bluetooth path".into(),
        );
    }
    let mut report = [0; REPORT_BYTES];
    for (direction, report_type) in [("input", HidP_Input), ("output", HidP_Output)] {
        // SAFETY: the preparsed data belongs to this collection. The length of
        // the local writable buffer matches the caps for both report types.
        let status = unsafe {
            HidP_InitializeReportForID(
                report_type,
                REPORT_ID,
                preparsed.0,
                report.as_mut_ptr(),
                REPORT_BYTES as u32,
            )
        };
        if status != HIDP_STATUS_SUCCESS {
            return Err(format!(
                "Nia87 Bluetooth {direction} report ID 6 is unavailable: HID status {status:#x}"
            )
            .into());
        }
    }
    Ok(device)
}

fn collection_bus(path: &[u16]) -> Result<Bus> {
    // SAFETY: null arguments create an initially empty local information set.
    let set = unsafe { SetupDiCreateDeviceInfoList(null(), null_mut()) };
    if set == -1 {
        return Err(error("Could not create a HID device information set"));
    }
    let set = InfoSet(set);
    let mut interface = SP_DEVICE_INTERFACE_DATA {
        cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
        ..Default::default()
    };
    // SAFETY: the caller supplies the NUL-terminated path used for CreateFileW.
    if unsafe { SetupDiOpenDeviceInterfaceW(set.0, path.as_ptr(), 0, &mut interface) } == 0 {
        return Err(error("Could not look up the opened Bluetooth HID path"));
    }
    let mut info = SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    };
    // SAFETY: the interface belongs to the live set and the info buffer is
    // initialized. SetupAPI fills DeviceInfoData and returns INSUFFICIENT_BUFFER
    // when the optional interface-detail buffer is null.
    let result = unsafe {
        SetupDiGetDeviceInterfaceDetailW(set.0, &interface, null_mut(), 0, null_mut(), &mut info)
    };
    let last_error = io::Error::last_os_error();
    // SAFETY: the interface was added to this set by SetupDiOpenDeviceInterfaceW.
    unsafe { SetupDiDeleteDeviceInterfaceData(set.0, &interface) };
    if result != 0 || last_error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
        return Err(
            format!("Could not find the Bluetooth HID device instance: {last_error}").into(),
        );
    }
    Ok(transport(info.DevInst).0)
}

impl BluetoothDevice {
    pub(crate) fn write_report(&self, report: &[u8; REPORT_BYTES]) -> Result<()> {
        if report[0] != REPORT_ID {
            return Err("Nia87 Bluetooth output report requires report ID 6".into());
        }
        let count = self.transfer(WRITE_TIMEOUT, |overlapped| {
            // SAFETY: the input stays live and unchanged until transfer returns.
            unsafe {
                WriteFile(
                    self.0.as_raw_handle(),
                    report.as_ptr(),
                    REPORT_BYTES as u32,
                    null_mut(),
                    overlapped,
                )
            }
        });
        match count.map_err(|err| format!("Could not write a Nia87 Bluetooth report: {err}"))? {
            Some(count) if count as usize == REPORT_BYTES => Ok(()),
            Some(_) => Err("Incomplete Nia87 Bluetooth output report".into()),
            None => Err(
                io::Error::new(io::ErrorKind::TimedOut, "Nia87 Bluetooth write timed out").into(),
            ),
        }
    }

    pub(crate) fn read_report(&self, timeout: Duration) -> Result<Option<[u8; REPORT_BYTES]>> {
        let mut report = [0; REPORT_BYTES];
        let count = self.transfer(timeout, |overlapped| {
            // SAFETY: the output buffer stays live and untouched until transfer returns.
            unsafe {
                ReadFile(
                    self.0.as_raw_handle(),
                    report.as_mut_ptr(),
                    REPORT_BYTES as u32,
                    null_mut(),
                    overlapped,
                )
            }
        });
        match count.map_err(|err| format!("Could not read a Nia87 Bluetooth report: {err}"))? {
            None => Ok(None),
            Some(count) if count != 0 && report[0] != REPORT_ID => Ok(None),
            Some(count) if count as usize == REPORT_BYTES => Ok(Some(report)),
            Some(_) => Err("Incomplete Nia87 Bluetooth input report".into()),
        }
    }

    fn transfer(
        &self,
        timeout: Duration,
        start: impl FnOnce(*mut OVERLAPPED) -> i32,
    ) -> io::Result<Option<u32>> {
        // SAFETY: unnamed manual-reset event with default security attributes.
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateEventW returned an owned event handle.
        let event = unsafe { OwnedHandle::from_raw_handle(event) };
        let handle = self.0.as_raw_handle();
        let mut overlapped = OVERLAPPED {
            hEvent: event.as_raw_handle(),
            ..Default::default()
        };
        let overlapped = &raw mut overlapped;
        let wait = if start(overlapped) != 0 {
            WAIT_OBJECT_0
        } else {
            let start_error = io::Error::last_os_error();
            if start_error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(start_error);
            }
            // Round submillisecond waits up and reserve u32::MAX for Win32 INFINITE.
            let milliseconds = timeout
                .as_nanos()
                .div_ceil(1_000_000)
                .min(u128::from(u32::MAX - 1));
            // SAFETY: this manual-reset event belongs to the pending operation.
            unsafe { WaitForSingleObject(event.as_raw_handle(), milliseconds as u32) }
        };
        let wait_error = match wait {
            WAIT_OBJECT_0 | WAIT_TIMEOUT => None,
            _ => Some(io::Error::last_os_error()),
        };
        let cancel = wait != WAIT_OBJECT_0;
        let mut count = 0;
        // SAFETY: release the report buffer, OVERLAPPED and event only after
        // synchronous/signaled completion or draining this canceled operation.
        let completed = unsafe {
            if cancel {
                CancelIoEx(handle, overlapped);
            }
            GetOverlappedResult(handle, overlapped, &mut count, i32::from(cancel))
        };
        if let Some(err) = wait_error {
            return Err(err);
        }
        if completed != 0 {
            // Also retain a report that completed in the race with cancellation.
            return Ok(Some(count));
        }
        let err = io::Error::last_os_error();
        if wait == WAIT_TIMEOUT && err.raw_os_error() == Some(ERROR_OPERATION_ABORTED as i32) {
            Ok(None)
        } else {
            Err(err)
        }
    }
}
