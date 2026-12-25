# Nia87 Bluetooth configuration

Pair the keyboard in the OS, wake it with a key press and open the native
configurator. If several connections are available, choose **Bluetooth**.
**Find connections** refreshes the choices. **Read / reconnect** retries
the selected device after sleep or an access change. On Linux, review the
[combined input permission](linux-install.md#bluetooth-access) first.

The CLI can target the Bluetooth device explicitly.

```sh
cargo run --locked -p byakko-cli -- devices
cargo run --locked -p byakko-cli -- --transport bluetooth read-settings
```

Use `--transport wired` for USB or `--transport receiver` for the 2.4 GHz
receiver. With multiple transports, the CLI requires an explicit choice.
A missing target or duplicate connection of the same kind stops the operation.
A reconnect cannot move a pending edit to another endpoint.

## Selection and reports

The native clients use the operating system's Bluetooth HID driver. Discovery
requires bus Bluetooth, VID/PID `3151:4013`, usage `FF55:0202` and the
[observed report shape](iced-discovery-acceptance.md#bluetooth-discovery).
Linux checks the combined report map, remote identity and opened hidraw node.
Windows checks the selected collection's ancestry, capabilities and report ID.
The first operation checks board `095F` via command `8F`. Native writes also
require firmware `0100` and active profile zero. The normal keymap read
supplies these values, or a feature-only client obtains them on its first save.

Each input or output is 66 bytes including the report ID. The 64-byte command
retains the checksum and offsets used on the cable. There is no receiver relay.

| Prefix | Handling |
| --- | --- |
| `06 55` | Send one command. For a getter, receive one reply. Scalar replies carry the opcode. Matrix, macro and picture pages use all 64 bytes as data. |
| `06 56` | Stream a lighting frame. The body starts with `0C 0D` for music or `0C 0E` for screen. |
| `06 66` | Decode the first three event bytes using the existing onboard notification rules. Ignore activity markers. |
| `06 88` | An echoed command indicates an unavailable controller. Press a key and retry manually. |

The `55` and `66` markers were also described for related keyboards in
[community protocol notes](https://github.com/echtzeit-solutions/monsgeek-akko-linux/blob/master/docs/PROTOCOL.md).
The Nia87 report ID, collection and command behavior are board-specific.

One getter can be outstanding. Unrelated input and repeated events do not
extend the two-second reply deadline. Configuration setters wait 300 ms per report for a
negative echo, in addition to normal feature pacing. A silent output carries
transport evidence only. Keymap, macro and settings saves verify a single
readback. Lighting and picture saves use transport acceptance. Use an explicit
read to verify them. There is no automatic command resend.

## Experimental Screen Follow and Music Follow

Choose Bluetooth, open Lighting and start the desired mode. Keep the keyboard
awake. Stop requests restoration of the saved lighting and checks the readback.
If restoration cannot be confirmed, wake the keyboard and use Read / reconnect
to inspect its state.

The native driver's Bluetooth frame builders use `56` in the same position
where configuration commands use `55`. The Bluetooth HID writer adds report
ID `06` once. Music packs two bands per byte, low nibble first, without a
checksum. Screen uses a checksummed RGB header. A hardware test confirmed
the lighting fix on one Bluetooth-connected Nia87. Screen checksum placement,
sustained streaming and the full set of modes still need independent checks.

The playback indicator describes levels sampled from the computer. It cannot
confirm that the keyboard displayed a frame. Each frame waits up to 30 ms
for errors. A negative echo or unexpected command reply stops streaming.
Starting a mode and restoring the previous lighting use configuration commands
and verify the settings by readback. There is no per-frame readback.

## Hardware coverage

Linux testing on one stock keyboard confirmed the board, firmware and active
profile, plus complete configuration captures before and after reversible
changes. The following checks used backups and independent verification.

- Both keymap layers matched after separate base and Fn edits.
- Debounce, sleep timing, backlight and automatic OS detection each changed
  and returned to the original four settings reports.
- An unassigned empty macro slot matched all 256 original bytes after
  restoration. All 50 slots matched in the complete comparison.
- One per-key color was changed. All 128 captured colors and the selector
  matched after restoration.
- Global brightness, speed, effect and options returned to their original
  values. Restoring literal white (`FF FF FF`) produced gray (`B4 B4 B4`).
  The [official white encoding](../Research/rgb-white-boundary-20260927.md)
  restored white using `FA FF FA`. Only the red and blue bytes at lighting
  offsets 5 and 7 differed in the complete comparison.

Onboard events were observed during shortcut use. Those Linux checks did
not cover each individual shortcut, long-term persistence, macro playback
or fault recovery. Wired USB and the [2.4 GHz receiver](nia87-receiver.md)
have separate streaming checks. Bluetooth is native only.
