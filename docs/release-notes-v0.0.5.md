# Byakko v0.0.5 Alpha

## Bluetooth lighting

Music Follow and Screen Follow now use the Nia87 Bluetooth streaming header.
This fixes a case where Byakko showed **Running** but the keyboard stayed dark.
The fix was confirmed on one physical Nia87 over Bluetooth. Other modes, long
sessions and Linux Bluetooth streaming still need broader testing.

## Session reports

Reproduce the issue, choose **Stop & restore**, then open **Diagnostics** and
choose **Save session report** before closing the app. Save one report per
mode or connection you test. The report works even if a keyboard read fails.

The report includes connection and lighting settings, audio level summaries,
frame counts, timing and the restoration result. An accepted frame tells you
the send succeeded. It cannot confirm what the LEDs displayed. No audio
recordings, screen samples, device paths, key bindings or macros are included.
The separate **Capture current** export still contains the full configuration.

## Downloads

- **Windows x64** — run the standalone EXE or extract the portable ZIP and
  launch `byakko-desktop.exe`.
- **Linux x86-64** — extract the portable tarball and run `./byakko-desktop`.
  For the standalone download, run `chmod +x byakko-v0.0.5-linux-x86_64`
  and launch `./byakko-v0.0.5-linux-x86_64`.
- **Debian or Ubuntu** — run `sudo apt install ./byakko_0.0.5-1_amd64.deb`.
- **Fedora** — run `sudo dnf install ./byakko-0.0.5-1.x86_64.rpm`.
- **Arch or EndeavourOS** — keep the Arch package and installer together and
  run `bash install-byakko-0.0.5-arch.sh` as your normal user.

Both portable archives include the CLI, documentation and notices. Add
`--demo` to try the desktop app without accessing a keyboard. On Linux,
use **Set up keyboard access** in the gear menu to review permissions.
Screen Follow requires X11. Music Follow requires PulseAudio or PipeWire
with PulseAudio support. Check downloads against `SHA256SUMS.txt`.
