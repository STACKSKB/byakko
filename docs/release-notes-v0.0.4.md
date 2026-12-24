# Byakko v0.0.4 Alpha

## Diagnostic captures

In **Diagnostics**, choose **Capture current**, then **Save captured file**.
Leave the field blank to save in `%LOCALAPPDATA%\Byakko\captures` on Windows,
enter an existing folder for a numbered JSON file, or enter a new file path.
Byakko shows the saved location and keeps existing files intact. If saving
fails, change the destination and retry without capturing again.

## Music Follow and Screen Follow

- Music Follow shows whether playback has detectable audio levels. Silent
  frames turn the lighting off. Check the default audio output if the
  indicator shows no signal.
- Choose **Stop & restore** before reading or switching connections. Byakko
  now checks restoration against the keyboard even when cached settings match.
- Bluetooth streaming remains experimental. The audio indicator measures
  playback on the computer and cannot confirm the keyboard's LED output.

## Downloads

On Windows x64, run the standalone executable or extract the portable ZIP
and launch `byakko-desktop.exe`. The ZIP includes the CLI, build information,
license and third-party notices. Linux users can build from the source ZIP
using `docs/source-build.md`.
