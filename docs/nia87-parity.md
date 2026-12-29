# Nia87 controls compared with Driver 2.1.97

This comparison covers the selected stock Nia87 and the source tree after
v0.0.5. See the [acceptance ledger](parity-status.md) for earlier hardware
observations. The downloaded v0.0.5 binaries predate the additions below.

## What the driver actually offers

The reference is the local 2.1.97 renderer bundle `main_ccea61a6.js`, SHA-256
`220C75F28257DDE0F665A7FE41880D11DD859333B31FD608B26FFDAD1F958217`.
The two `yc3121_nia87_soc` registrations use VID 3151, PID 4015 or 4011,
layout `nc`, settings `Iu`, one Base map and one Fn map. The model factory
selects `Pft`. For a device-free comparison, isolate the renderer from HID,
IPC and network services, supply the selected registration and a local
configuration to the device store, then inspect the page router, header
and configuration menu. Follow the rendered actions through their handlers.
Synthetic values and transport badges do not establish live device behavior.
The selected registrations do not establish official Bluetooth support.

| Selected driver surface | Byakko desktop and WebHID | Difference or limitation |
| --- | --- | --- |
| Main and FnSetting | Regular keys, Ctrl/Alt/Shift/Win combinations, disabled assignments, media, mouse buttons, wheel, macro modes, Base Fn assignment | **Reset key** stages the original physical usage of one of 86 writable Base keys. Review and save explicitly. The physical Fn key, system positions on Fn and Fn+Esc stay protected. No inferred Fn defaults. |
| Configuration menu | Under **Typing preset** or **Presets**, save a new key preset file or stage it for review. The file covers editable Base and Fn assignments. | Use filenames to organize presets. No in-app Add/Rename/Delete list or cloud Share. Macro references, opaque or unadvertised values and reserved positions are excluded and kept on the target. No raw configuration import. |
| Other Setting | Debounce (Key Sensitivity) 1–10, automatic OS detection, separate radio and Bluetooth light-off (1–60 min) and sleep (10–60 min) controls, explicit read | The timer names now distinguish backlight off from sleeping. Existing field IDs and wire order are unchanged. The report-rate catalog lacks the selected keyboard UI flag. No setter is exposed. |
| Macro | Record, add/edit/remove events, clear, measured or fixed delay, slot storage, counted, toggle and hold playback bindings | Saving a program or binding does not establish its physical playback or timing. Recording is local to the configurator. |
| Light | Off plus the 22 selected catalog modes, including per-key lighting, Screen Follow and both music modes | The native client uses OS samplers. Browser capture requires user selection and a supported audio source. Neither client enables Backlight automatically. |
| Light Edit and My Work | Layer 1/2/3, brush, random color per painted key, **Clear frame**, static PNG preview and export, local Looks, explicit preview apply | Byakko uses files in place of a managed Upload/Delete gallery. PNG is the supported image format. Ordinary paints autosave. Artwork and Clear frame are previews until **Apply look**. |
| Header and About | Diagnostics displays the app version and shows firmware and profile after a verified keymap read. Local appearance settings are available. | No device-wide factory reset, firmware upgrade, vendor updater, account, online sharing, or matching language and background-image controls. Whole-archive restore remains deferred. |

The selected UI has no gamepad, Snap, magnetic-switch or screen-device
configuration panel. A shared encoder or command number alone does not
establish board support. See the [static inventory](feature-inventory.md).
The official timed settings exchanges include 0x17 for automatic OS selection,
0x11 for sensitivity and 0x12 for the four little-endian timers. The observed
Light Edit save selects the picture effect when needed and sends seven 0x0C
pages. Byakko keeps transport acceptance distinct from a later explicit read.

## Using the new controls

- **Keys** → select a changed Base key → **Reset key** → review → **Save assignments**.
  **Save new preset** writes the current assignments including drafts to a
  new JSON file. Finish or revert pending edits before staging another file.
  Staging a preset makes no device request.
- **Lighting** → **Per-key colors** → select a layer and load its colors.
  Choose **Clear frame** for a blank preview, or **Preview PNG** for a static
  image up to 20 MiB and 16 megapixels. Byakko stretches the image to the
  board, samples each key center and blends transparency over black. **Save
  PNG** exports all 87 displayed colors. Reopening this PNG preserves them.
  **Revert preview** discards the preview without sending a frame.
- **Lighting** → a Follow mode. If prompted, go to **Settings**, read and
  enable Backlight, then save it. **Stop & restore** sends the saved onboard
  bytes and checks a fresh reply. A different reply means restoration failed.
  A missing reply leaves restoration unverified. Read Lighting before retrying.

## Transport and remaining checks

| Path | Implemented | Evidence still needed |
| --- | --- | --- |
| Native USB, receiver, Bluetooth | Selected-device configuration and Follow, including baseline restoration | The short Windows receiver checks and one confirmed Bluetooth lighting fix do not qualify sustained streaming, every variant, or interrupted restoration. |
| WebHID USB and receiver | Device-bound feature queue, simulated Follow, stop and error handling. The receiver validates the paired board and relays both length and payload. | Physical receiver capture and recovery, browser audio permissions, notification delivery on the receiver. No WebHID Bluetooth path. |
| Linux | Native build, demo and simulated operations | Actual access, notifications, input, audio, keyboard saves and playback. Native screen capture requires X11. Wayland capture is unsupported. |

For a coordinated hardware check, save a diagnostic capture, record the
current effect and choose a single connection. Try Screen Follow with solid
colors and Music Follow 2 and 3 with playback and silence. Stop each mode,
compare the restored effect and use one explicit lighting read. Repeat with
window close. Separately, on a test board, check macro playback, layer 2/3
persistence after power cycling and recovery from an interrupted write.
Never interrupt a write on a daily-use keyboard to qualify recovery.
