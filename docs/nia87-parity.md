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
| Main and FnSetting | Regular keys, Ctrl/Alt/Shift/Win combinations, disabled assignments, media, mouse buttons, wheel, macro modes, Base Fn assignment | **Reset key** stages the original physical usage on 86 writable Base positions or the captured factory assignment on 66 editable Fn positions. The physical Fn key, System keys on Fn and Fn+Esc stay protected. |
| Configuration menu | Save, select, rename or delete local Base and Fn presets. Stage a saved preset for review or use JSON files. | Presets preserve macro references, unrecognized assignments and protected positions on the target. They contain no raw configuration or macro programs. |
| Other Setting | Debounce (Key Sensitivity) 1–10, automatic OS detection, separate radio and Bluetooth light-off (1–60 min) and sleep (10–60 min) controls, explicit read | The timer names now distinguish backlight off from sleeping. Existing field IDs and wire order are unchanged. The report-rate catalog lacks the selected keyboard UI flag. No setter is exposed. |
| Macro | Record, add/edit/remove events, clear, measured or fixed delay, slot storage, counted, toggle and hold playback bindings | Saving a program or binding does not establish its physical playback or timing. Recording is local to the configurator. |
| Light | Off plus the 22 selected catalog modes, including per-key lighting, Screen Follow and both music modes | The native client uses OS samplers. Browser capture requires user selection and a supported audio source. Neither client enables Backlight automatically. |
| Light Edit and My Work | Layer 1/2/3, brush, random color per painted key, **Clear frame**, static PNG preview and export, local Looks, explicit preview apply | The local lighting gallery saves named frames and brush settings. Rename or delete a saved look, or preview it on a loaded layer. Ordinary paints autosave. Artwork, saved looks and Clear frame remain previews until **Apply look**. |
| Header and About | Diagnostics displays the app version and shows firmware and profile after a verified keymap read. Diagnostics also offers confirmed **Factory reset** on USB and 2.4 GHz. Local appearance settings are available. | Bluetooth reset is unsupported. Firmware flashing, vendor login, cloud sharing and full archive restore are outside this workflow. The app does not match the driver's language or background image options. |

The selected UI has no gamepad, Snap, magnetic-switch or screen-device
configuration panel. A shared encoder or command number alone does not
establish board support. See the [static inventory](feature-inventory.md).
The official timed settings exchanges include 0x17 for automatic OS selection,
0x11 for sensitivity and 0x12 for the four little-endian timers. The observed
Light Edit save selects the picture effect when needed and sends seven 0x0C
pages. Byakko keeps transport acceptance distinct from a later explicit read.

## Using the new controls

- Select a changed Base or Fn key and choose **Reset key**. To stage the
  editable Fn defaults together, choose **Fn** → **Typing preset** (web
  **Presets**) → **Stage Fn defaults**. Review the changes before saving.
- **Keys** → **Typing preset** → **Configuration gallery** (web **Keymap**
  → **Presets** → **Key preset gallery**). Name and save the current
  assignments, including drafts. Finish or revert pending edits before
  staging another preset. Staging makes no device request. JSON file
  export and import remain available.
- **Lighting** → **Per-key colors** → select a layer and load its colors.
  Choose **Clear frame** for a blank preview, or **Preview PNG** for a static
  image up to 20 MiB and 16 megapixels. Byakko stretches the image to the
  board, samples each key center and blends transparency over black. **Save
  PNG** exports all 87 displayed colors. Reopening this PNG preserves them.
  **Lighting gallery** saves the displayed frame with its brush color and
  random-color setting. Preview a saved look on the desired layer before
  applying it. **Revert preview** discards the preview without sending a frame.
- **Lighting** → a Follow mode. If prompted, go to **Settings**, read and
  enable Backlight, then save it. **Stop & restore** sends the saved onboard
  bytes and checks a fresh reply. A different reply means restoration failed.
  A missing reply leaves restoration unverified. Read Lighting before retrying.

## Reset scope and evidence

The selected driver has no populated default Fn matrix and its per-key
fallback uses the physical usage. Byakko uses the observed factory bindings
for firmware `0x0100`, profile 0. Eight Fn pages read after an onboard
reset matched a separate stock capture. The SHA-256 of the 512 bytes was
`f0a724ffe4e37e61700e09d802fb85412560dd9f4f03634dcb333960596c942e`.
F1–F12 restore brightness down/up, Win+Tab, Win+E, mail, browser home,
previous, play/pause, next, mute, volume down/up. The other 54 editable
positions return to the zero binding. Bulk staging preserves macro references
and unknown assignments. Protected positions remain unchanged.

**Diagnostics** → **Factory reset** → **Reset keyboard** can erase onboard
changes. Finish edits and previews first. Use only a keyboard you can afford
to reset. Keep it connected throughout. Byakko first saves both maps, settings,
global lighting, the current picture and all 50 macro slots locally. Lighting
then changes temporarily while Byakko selects and reads the remaining per-key
layers. Each read checks the active layer first. Byakko restores and verifies
the original global lighting and saves a second backup that includes all
three layers. A failed capture, restoration check or backup blocks the reset.
After an accepted send, **Save captured file** exports the complete backup.
There is no full restore button. Local galleries are separate.

To reproduce the command check without a keyboard, instantiate the selected
registration with a recording feature writer and invoke its `setReSet`
handler. Both registrations emit a 64-byte zero-filled buffer with opcode
`02` and checksum type 0 (BIT7). The helper adds `FD` at offset 7 before
HID submission. Byakko applies that checksum, uses the selected transport
once, waits two seconds and refreshes loaded features. Transport acceptance
alone does not establish that the firmware reset. If submission is uncertain,
read or reconnect before editing. Byakko never retries the reset automatically.

## Transport and remaining checks

| Path | Implemented | Evidence still needed |
| --- | --- | --- |
| Native USB, receiver, Bluetooth | Selected-device configuration and Follow, including baseline restoration | The short Windows receiver checks and one confirmed Bluetooth lighting fix do not qualify sustained streaming, every variant, or interrupted restoration. |
| WebHID USB and receiver | Device-bound feature queue, simulated Follow, stop and error handling. The receiver validates the paired board and relays both length and payload. | Physical receiver capture and recovery, browser audio permissions, notification delivery on the receiver. No WebHID Bluetooth path. |
| Linux | Native build, demo and simulated operations | Actual access, notifications, input, audio, keyboard saves and playback. Native screen capture requires X11. Wayland capture is unsupported. |

Windows checks covered Fn defaults over USB and factory reset over both
USB and the 2.4 GHz receiver. Both automatic backups matched separate reads
of all three layers. After developer-assisted restoration, fresh reads matched
both keymaps, settings, macro slots, global lighting and each layer. These
checks did not include a power cycle.

On the receiver, the first automatic refresh failed even though the keyboard
had reset. A later **Read / reconnect** succeeded. If this happens, use that
control to check the keyboard before editing. Do not repeat the reset to
refresh the display. No Bluetooth reset command has been established.

For a coordinated hardware check, save a diagnostic capture, record the
current effect and choose a single connection. Try Screen Follow with solid
colors and Music Follow 2 and 3 with playback and silence. Stop each mode,
compare the restored effect and use one explicit lighting read. Repeat with
window close. Separately, on a test board, check macro playback, layer 2/3
persistence after power cycling and recovery from an interrupted write.
Never interrupt a write on a daily-use keyboard to qualify recovery.
