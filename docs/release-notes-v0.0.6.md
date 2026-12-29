# Byakko v0.0.6 Alpha

## Nia87 keymaps and lighting

- Save named Base and Fn assignments in the local **Configuration gallery**. Stage a preset for review before writing it to the keyboard.
- Use **Reset key** for one assignment or **Stage Fn defaults** for all editable Fn positions. Protected system keys and Fn+Esc stay protected.
- Save per-key colors and brush settings in the **Lighting gallery**. Preview a PNG, paint with random colors, or export the displayed colors as a PNG.
- See the firmware and active profile in **Diagnostics** after reading the keyboard.

The optional WebHID client also supports the galleries and Follow modes over the 2.4 GHz receiver. Browser receiver streaming has been tested with simulated devices. The native apps remain the recommended choice for hardware use.

## Factory reset

**Diagnostics → Factory reset** can erase onboard changes. Keep the keyboard connected. Byakko temporarily switches lighting effects to back up all three layers, then verifies the original effect and saves the complete backup before sending reset. If a required backup or verification fails, reset is blocked.

**Save captured file** exports the pre-reset backup after an accepted reset. Store it privately because it contains key assignments and macros. There is no whole-backup restore button. Ordinary diagnostic captures still read only the current picture.

Reset was tested on Windows over USB and the 2.4 GHz receiver. On the receiver, the first automatic refresh failed even though the reset succeeded. If that happens, use **Read / reconnect** before editing. Do not repeat the reset. Bluetooth reset is unavailable.

## Downloads

- **Windows x64** — run the standalone EXE or extract the portable ZIP and
  launch `byakko-desktop.exe`.
- **Linux x86-64** — extract the portable tarball and run `./byakko-desktop`.
  For the standalone download, run `chmod +x byakko-v0.0.6-linux-x86_64`
  and launch `./byakko-v0.0.6-linux-x86_64`.
- **Debian or Ubuntu** — run `sudo apt install ./byakko_0.0.6-1_amd64.deb`.
- **Fedora** — run `sudo dnf install ./byakko-0.0.6-1.x86_64.rpm`.
- **Arch or EndeavourOS** — keep the Arch package and installer together and
  run `bash install-byakko-0.0.6-arch.sh` as your normal user.

Both portable archives include the CLI, documentation and notices. Add
`--demo` to try the desktop app without accessing a keyboard. On Linux,
use **Set up keyboard access** in the gear menu to review permissions.
Screen Follow requires X11. Music Follow requires PulseAudio or PipeWire
with PulseAudio support. Check downloads against `SHA256SUMS.txt`.
