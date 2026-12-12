# Native keyboard discovery

The Nia87 composition root maps its read-only HID configuration-collection
enumeration to a backend-neutral desktop availability state. The discovery
worker has one outstanding scan. It uses OS metadata, including zero-access
HID handles on Windows, and sends no feature reports. At startup Iced
attaches a serialized executor to a single matching collection. A wired
collection and a receiver together require an explicit transport choice.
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

When discovery finds the recognized Nia87 Bluetooth collection and no
configurable USB endpoint is available, the desktop identifies the Nia87
Bluetooth connection and suggests the cable or 2.4 GHz receiver for
configuration. Other Bluetooth keyboards get the generic hint. If an earlier
connection was lost, the desktop keeps its selection and edits. The receiver
itself appears on the USB bus.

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

On the observed Linux connection, the OS also exposed Bluetooth LE service
`FFF0` with `FFF1` for notifications and `FFF2` for writes. The CLI inventories
HID metadata only. Physical Windows Bluetooth discovery, board identity
exchange, command framing and timing still need hardware evidence.
Configuration, including Bluetooth sleep timers, uses the USB cable or receiver.
