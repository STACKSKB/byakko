# Pre-alpha support and recovery

Current scope: source-only native Rust/Iced desktop and separate CLI, Windows
and Linux, Nia87 stock firmware over USB. The observed USB board uses firmware
`0x0100`, profile 0, VID/PID `3151:4015`, and the validated configuration HID
collection. A narrowly tested `3151:4011` 2.4 GHz relay path is documented in
[Nia87 receiver support](nia87-receiver.md); its physical acceptance and
platform limits remain bounded to that evidence. Matching IDs alone do not
establish another board's write compatibility. QMK/VIA, macOS and unverified
browser receiver behavior remain outside this pre-alpha. Current UI text is
English.

## What sends a write

Keys and macros retain explicit staged saves. Lighting controls automatically
send choices; RGB/picture edits coalesce while idle and after picker release.
Clicking a key in per-key mode paints it with the retained brush. Settings queue
one field per transaction. The default idle delay is 2000 ms; see
[desktop configuration](desktop-configuration.md). Navigation itself sends no
read; connection initialization loads scalar features once and passively scans
macro slots. Selecting an editable macro reads that slot.

Before a setter, the native transaction saves its cached before-image to a new
backup file. Keymaps, macros and settings verify affected-feature readback.
Ordinary lighting and picture uploads report **transport acceptance**, not
verified firmware persistence. Explicit later reads carry readback evidence.
Host-lighting restoration still requires verified readback. The public Iced
Diagnostic capture page captures and exports diagnostic native archives;
full archive import/review/restore is deferred from the pre-alpha UI. Normal
feature writes continue to save their automatic per-feature before-image
backups. A changed lighting selector invalidates dependent picture data.

## Evidence and remaining limits

| Area | Recorded acceptance | Still to verify |
| --- | --- | --- |
| Keymap, macro, settings | Windows reversible native/CLI writes and full readback; Linux read-only baselines | Broader physical key/macro playback, timing, sleep behavior, persistence; Linux writes and final GUI behavior |
| Ordinary lighting/picture | Windows physical presets, steady/hue response, retained brush; twelve consecutive bulk uploads and later full picture readback. Linux fixed-camera steady-green 4→1 dimming and full baseline restoration | Interrupted-upload recovery, broader effect/selector behavior, persistence and Linux picture writes |
| Native archives | Iced capture/export diagnostic tool; complete captures use one sweep | Restore is deferred from the public UI. Older Windows collateral changes remain unresolved; exact native restore must report nonidentical white bytes under the intentional official convention. Retained developer restore APIs are research-only |
| Host screen/music | Headless lifecycle plus earlier research-backend physical evidence | Current Iced streaming, focus/close/disconnect restoration and Linux routing/runtime |
| 2.4 GHz receiver | Windows `3151:4011` paired-board identity and bounded feature reads; Iced keymap, settings, lighting, picture and macro storage writes with exact restoration; physical F12→F11 output, camera RGB evidence and natural sleep/wake draft recovery; short Windows Screen Follow and Music Follow 2 streams with verified restoration | Macro playback, physical inactivity timing, power-cycle persistence, interrupted-write recovery, sustained host streaming, browser physical WebHID, native input notifications and Linux hardware/udev access; see [receiver evidence](nia87-receiver.md) |
| Linux GUI | Earlier X11 demo startup | Current rendered interaction and Wayland startup; screen capture is X11-only |

See [parity ledger](parity-status.md), [Linux handoff](linux-handoff.md), and the
[2026-09-24 picture evidence](../Research/official-picture-capture-20260924.md)
for exact dated sources. Earlier research-app behavior is not automatically
acceptance of the Iced UI. No blanket efficiency or complete-parity claim is made.

## If a write fails

1. Keep the error text and backup path. A failure does not mean no report reached
   the keyboard. Do not repeatedly click Save or run unrelated setters.
2. A **Verified** recovery means the affected before-image was read back and
   matched. The original save still failed; retain the draft and inspect the error.
3. **Failed** means recovery readback proved a mismatch. **Unverified** means
   the application cannot establish the resulting state. Neither means saved.
   **NotAttempted** means the transaction did not attempt recovery; inspect the
   reported preflight/backup error.
4. Preserve the durable backup and obtain an explicit read after the connection
   is usable. Do not stage another edit from an uncertain baseline. If a read
   fails, retain the failure and stop; ask for help with the exact artifacts.
5. For native macro backups, the CLI has `plan-restore-macro` and `restore-macro`.
   Other feature backups are diagnostic/native formats, not interchangeable
   editable snapshot files. Do not feed them to an unrelated apply command.

Backups live in the `backups` subdirectory of the normal-user data location:
`%LOCALAPPDATA%\Byakko` on Windows, or `$XDG_DATA_HOME/byakko` (falling back to
`~/.local/share/byakko`) on Linux. Full locations and fallbacks are in
[local storage](local-storage.md). Backup/export files are not overwritten.

The known archive fault changed an unplanned macro and picture slot; a later
explicit restore verified, but automatic recovery's cause/coverage remains
unresolved. Nia87 global lighting intentionally follows the official semantic
`FFFFFF` → wire `FAFFFA` → semantic `FFFFFF` convention. The
[Windows boundary comparison](../Research/rgb-white-boundary-20260927.md) found
literal native `FFFFFF` becomes `B4B4B4`, rather than a general channel cap.
Exact archive verification still reports nonidentical native bytes; this white
convention is not a bug or release gate. Full archive restore remains deferred
from the public pre-alpha UI; deferral does not resolve the collateral/recovery
failure. Keep
[the fault evidence](../Research/configuration-fault-verification.md) open.
Do not repeat the old multi-section fault example unattended or assume it
matches your current baseline. Any new fault test needs a reviewed before-image,
exact planned writes, retained trace and an agreed recovery procedure.

## Reporting a problem

Provide the source revision, OS/display session, firmware if known, feature and
exact actions, error text, and whether the result was transport-accepted or
readback-verified. Build failures should include the build command and toolchain.
For device failures, retain before/after snapshots and the named backup locally.
Review them before sharing: macro/keymap files can contain personal content.
Attach only the relevant evidence to the conversation with the maintainer; no
telemetry, account or automatic report submission is involved.
