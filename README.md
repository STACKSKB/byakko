# Byakko — v0.0.6 Alpha

Byakko configures the **Menel Nia87** over wired USB, its 2.4 GHz receiver or Bluetooth
on Windows and Linux. Built with Rust and Iced, it uses the keyboard's stock
firmware and direct HID access. No vendor software, browser or background
service is needed.

**This is experimental alpha software.** Hardware validation is still in
progress, and recovery from every failed write is not guaranteed. The current
application is on [`master`](https://github.com/STACKSKB/byakko/tree/master).
See the [v0.0.6 alpha release notes](docs/release-notes-v0.0.6.md) for package and launch instructions.
For tested controls and hardware limitations, see the [Nia87 driver comparison](docs/nia87-parity.md).

## What it does

- Edit base and Fn key assignments, including shortcuts and macro bindings.
- Record and edit macros, name them locally, and import/export portable macro files.
- Choose onboard lighting effects or edit per-key RGB in layers 1, 2 and 3
  (Fn+Z, Fn+X and Fn+C).
- Run screen-following and music-following lighting, with live music controls.
- Edit supported keyboard settings and export diagnostic captures.
- Refresh affected features when the keyboard sends onboard-change events,
  while retaining unfinished edits.

The independent CLI supports discovery, reads, snapshot planning/apply and
archive comparison through the same application core. Use `byakko-cli --help`
for its commands.

The optional [WebHID browser configurator](docs/webhid-browser.md) provides the
same core editing workflows through a self-contained static page. It runs HID
operations and storage locally in a compatible browser; see its documented
hardware acceptance limits before relying on a write.

The independent [keyboard tester](docs/keyboard-tester.md) checks ordinary
browser key input across ANSI, ISO and JIS presets. It builds into a lightweight
standalone HTML page or an uploadable WordPress shortcode plugin, without loading
the configurator or requesting device access.

## Getting started

See [Build from source](docs/source-build.md) for Windows and Linux prerequisites,
commands and output locations. To try the interface without a keyboard:

```sh
cargo run --release --locked -p byakko-desktop -- --demo
```

Omit `--demo` to use a connected Nia87. Connect by cable or receiver,
or pair [Bluetooth](docs/nia87-bluetooth.md) in the operating system. Close
other keyboard configurators before starting. Choose a connection if more
than one is available.

On Linux, open the gear menu. Choose **Set up keyboard access** for USB.
Receiver live updates and [Bluetooth access](docs/linux-install.md#bluetooth-access)
each require separate consent because those interfaces also carry typing
and pointer reports.

Key assignments and macros have explicit save controls. Lighting and settings
changes save automatically after a short delay. Per-key RGB starts by selecting
and loading a layer; apply pending colors before switching layers. Before-image
backups, galleries and local macro names use the [normal-user data directory](docs/local-storage.md).

Save named key presets and per-key lighting looks locally. Restore one Fn
assignment or stage the editable Fn defaults for review. **Diagnostics**
offers a [factory reset](docs/nia87-parity.md#reset-scope-and-evidence)
over USB and 2.4 GHz. It can erase onboard changes. Byakko temporarily
switches effects to back up all three lighting layers, then verifies the
original lighting before sending reset. Whole-archive restore is unavailable
in the UI.

## Alpha limits

- The native client targets the stock Nia87.
  QMK/VIA, other keyboards and firmware flashing are outside this version.
- [Native Bluetooth](docs/nia87-bluetooth.md) is experimental. Use USB or
  the 2.4 GHz receiver if Bluetooth configuration is unavailable.
  Screen Follow and Music Follow passed short Windows tests on the
  [2.4 GHz receiver](docs/nia87-receiver.md). A hardware test confirmed
  the Bluetooth lighting fix on one Nia87. Coverage of other modes and
  platforms remains incomplete.
- Fn system keys and Fn+Esc (factory reset) are protected from reassignment.
- Diagnostic archives can be captured and exported in the UI; restoring a full
  archive is not a public feature. Historical recovery failures remain unresolved.
- Physical layer 2/3 RGB persistence, some macro playback cases, host-lighting
  restoration and Linux hardware/runtime behavior still need acceptance checks.
  Passing software tests does not establish those results.
- Linux permissions for native onboard-change notifications still need validation; manual reads remain available.
- Linux screen-following needs X11; Wayland screen capture is unsupported.
  Music-following needs PulseAudio or a compatible PipeWire PulseAudio service.
- The interface is currently English. Translations and wider hardware support
  remain future work.

Current checks and their boundaries are recorded in the
[rewrite acceptance notes](docs/rewrite-acceptance-20260927.md).
When reporting a problem, include the source revision or package name, OS,
keyboard connection, steps to reproduce, and the complete error message.
For lighting problems, stop Follow and save a [session report](docs/local-storage.md#diagnostics)
before closing Byakko.

## Development

The application separates portable domain/editor logic (`byakko-core`), native
device and OS effects (`byakko-devices`), Iced forms/views (`byakko-desktop`), and
CLI parsing/output (`byakko-cli`). Editors share one baseline/draft lifecycle;
feature-specific rules stay with their implementations.

- [Engineering status and ownership](docs/engineering-status.md)
- [Engineering rules](AGENTS.md) and [rewrite constraints](docs/rewrite-constraints.md)
- [Build and local verification](docs/source-build.md)
- [Dependency/source inventory](docs/dependency-source-audit.md)

Older architecture and acceptance documents are historical evidence, not the
current application design. Research captures and vendor material are not
product assets or build dependencies. The patched Iced renderer is included in
the checkout.

## License

Byakko-owned code, documentation and assets are **GPL-3.0-or-later**. See
[LICENSE](LICENSE). Byakko is distributed without warranty.

Third-party material retains its own licenses and notices. The vendored
`iced_tiny_skia` renderer retains its [MIT license](vendor/iced_tiny_skia/LICENSE)
and [patch provenance](vendor/iced_tiny_skia/BYAKKO-PATCH.md).
