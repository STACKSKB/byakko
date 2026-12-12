# Native keyboard discovery

The Nia87 composition root maps its read-only HID configuration-collection
enumeration to a backend-neutral desktop availability state. The discovery
worker has one outstanding scan. It uses OS metadata, including zero-access
HID handles on Windows, and sends no feature reports. At startup Iced
attaches a serialized executor to a single matching collection. When several
transports are present, choose wired USB, the 2.4 GHz receiver or Bluetooth
explicitly.
Every later device open checks the selected path and HID collection metadata, including setter-handle reopens
and archive recovery readback. Idle scans notice removal and retry a read after
reconnection to the pinned endpoint. Same-transport duplicates and enumeration
errors prevent selection. **Find connections** requests another scan while a
healthy notification listener is active.

The session preserves staged drafts on disconnect. On reconnection a complete
read verifies the baseline or reports a conflict; it never applies a draft
automatically. An uncertain write or conflict suspends automatic rereads until
the user explicitly requests one. Scan tickets and connection generations reject
late results, and the desktop drains late executor completions after disconnect.

Headless tests cover no device, one or multiple matches, enumeration error,
draft retention, stale completion rejection and failed-write behavior. Physical
read-only enumeration on the attached Windows machine returned exactly one
`3151:4015` configuration collection at interface 2 and usage `FFFF:0002`.
It sent no HID reports. Physical unplug/replug, Linux runtime permissions,
multiple-device identity and clean
machine startup still need acceptance. The pin includes the OS-reported USB
parent when available. A physically identical replacement at the same path
and parent, or a receiver re-paired to another Nia87, can present identical
metadata. Start a fresh session when deliberately making either change.
See the [receiver evidence](nia87-receiver.md) for the scope of the Windows
checks and the remaining physical verification.

## Bluetooth discovery

A matching [Bluetooth configuration endpoint](nia87-bluetooth.md) joins
the same chooser as wired USB and the 2.4 GHz receiver. The receiver itself
appears on the USB bus. Other Bluetooth keyboards get a generic hint. If an
earlier connection was lost, the desktop keeps its selection and edits.

To inspect Bluetooth HID metadata locally, run the following command once
with the keyboard disconnected, then again after connecting it through the
operating system. Compare the entries that appeared.

```sh
cargo run --locked -p byakko-cli -- devices --bluetooth
```

The command lists all visible Bluetooth HID devices, including non-keyboard
collections. It does not pair devices, scan for nearby radios, read keystrokes
or exchange configuration reports. It omits device paths, names and addresses.
An empty list means no Bluetooth HID entries were visible to this scan.

- IDs and usages are hexadecimal. On Linux a single hidraw device may contain
  multiple application collections. The `keyboard` field indicates whether one
  has Generic Desktop keyboard usage, even if the displayed usage is vendor-specific.
  `reports.descriptor_hex` contains the report map from sysfs when available.
  Missing report metadata appears as `null`.
- Windows lists each top-level collection separately. The maximum input,
  output and feature lengths include the report ID byte when present, with a
  zero prefix for unnumbered reports. See Microsoft's
  [HIDP_CAPS reference](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/hidpi/ns-hidpi-_hidp_caps).
- `nia87_vendor_collection` marks the Bluetooth HID identity `3151:4013` with
  the observed `FF55:0202` vendor collection. Linux checks the report map for
  report ID 6, 65 payload bytes each for input and output, and no feature report
  in that collection. The displayed Linux usage can still be `0001:0006` for
  the combined keyboard and vendor collections. The Windows match uses the
  top-level vendor usage and 66-byte input and output capabilities, including
  the report ID byte, with zero feature bytes.

A Linux match requires a nonempty HID remote identity to become a
configuration candidate. Devices without it remain visible in diagnostics.
The observed Bluetooth LE service `FFF0` with characteristics `FFF1` and
`FFF2` is unused. The native clients use numbered Bluetooth HID reports.
The metadata command performs no board check. The selected worker verifies board identity before
reading configuration. Physical Windows Bluetooth operation remains unverified.
