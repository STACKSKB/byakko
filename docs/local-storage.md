# Local files

The native GUI uses a stable per-user data directory, independent of the
shortcut's working directory or the executable's installation folder:

| Platform | Data directory |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Byakko`; fallback `%USERPROFILE%\AppData\Local\Byakko` |
| Linux | `$XDG_DATA_HOME/byakko`; fallback `$HOME/.local/share/byakko` |

Environment paths must be absolute and representable as UTF-8 for the GUI's
text-based export fields. Windows drive-rooted and UNC paths are accepted.
If no usable root exists, or
the directory cannot be created, GUI startup reports an error before opening
the keyboard. It does not silently put backups in a temporary directory.

Automatic GUI transaction backups go in the `backups` subdirectory.
Macro import/export uses the path entered in its file field.

## Galleries and reset backups

Named Nia87 key presets and saved lighting frames share
`galleries/nia87/gallery.json` under the data directory. The gallery is local
to the OS user. A second window must reload after a conflicting edit. The
browser keeps separate galleries and backups in IndexedDB for the current
site and browser profile. Clearing site data removes those copies.

Factory reset saves two private backups. Before switching lighting layers,
the desktop writes `backups/before-reset-selection-<stamp>.json` with the
ordinary diagnostic capture. After verifying the original effect, it writes
`backups/before-factory-reset-<stamp>.json` with all three lighting layers.
The web client commits the corresponding `factory-reset-start` and
`factory-reset` records under **Backups**. These can contain personal
key assignments and recorded macros. Keep them private.
See [reset scope](nia87-parity.md#reset-scope-and-evidence).

## Diagnostics

For Music Follow or Screen Follow issues, reproduce the problem, stop Follow
and choose **Diagnostics → Save session report** before closing Byakko.
This works offline and does not read or change the keyboard. Only the latest
attempt is retained. Save a report after each mode or connection you test.

The report (`byakko-session-1.json`, then the next available number) includes
the app version, OS, current connection and cached feature status. It records
the transport, lighting settings and backlight state known at startup, plus
timings, frame counts, parameter changes, failures and restoration results.
Missing values mean the information was unavailable. Audio levels summarize
attempted band frames. Replaced frames were superseded while waiting to send.
An accepted frame means the host send call succeeded. Only a visual check can
confirm LED output. The report excludes audio recordings, sampled screen colors,
device paths, free-form error messages, key bindings and macros.

For a full configuration, **Capture current** keeps the keyboard's stored
configuration in memory, including key bindings and macros. Review it before
sharing. Choose **Save captured file** to write it to disk.

Both exports share a destination field. Leave the field blank to
save under `captures` in the data directory, enter an existing folder for a
numbered file such as `byakko-capture-1.json`, or enter a complete new file
path. The screen shows the saved path. If a save fails, change the destination
and retry without capturing again. Exports never overwrite existing files.

Macro Studio's **Save Labels** stores all50 slot names in
`macro-labels/nia87/label-NNNNNNNNNNNNNNNNNNNN.json`. These are local per-slot
preferences shared by Nia87 keyboards on this computer, not names read from
device memory or proof of an individual keyboard's identity. Names load on
the next GUI start. Saving labels does not apply a macro, change a binding,
or persist its play-mode selection. Macro JSON exports still include their name
and selected play mode.

Label saves create numbered snapshots and leave older files intact. The newest
snapshot must validate before loading; a damaged newest file produces a visible
error instead of silently showing older labels. Names are limited to256 UTF-8
bytes and each snapshot to32 KiB. Unsaved name changes stay visibly marked.

Existing files from older builds stay where they were created. Byakko does not
move or delete them; an old archive can still be opened by its explicit path.
CLI commands and research examples retain their explicit path arguments and
documented backup locations. No cloud account or network storage is involved.
