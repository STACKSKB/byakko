//! Whole-configuration capture, apply, and recovery on one locked HID session.
use super::apply_error::{ApplyResult, not_attempted};
use super::transaction::{no_logical_setter_sent, pacing, save_encoded_backup};
use super::{
    FeatureSetter, Handle, Result, Selection, Session, lighting_restore_report,
    read_lighting_on_device, read_macro_on_device, read_picture_on_device, read_settings_on_device,
    snapshot_on_device, write_binding, write_lighting_report, write_macro_bytes,
};
use byakko_core::contract::{ApplyFailure, Recovery};
use byakko_core::model::archive::NativeArchive;
use byakko_protocol::nia87::{
    archive_adapter, configuration::Configuration, lighting::Lighting, protocol,
    reset_backup::Capture,
};

/// A reset has no reversible setter. Capture on the same locked handle and do
/// not submit the command until the full before-image has been persisted.
pub(super) fn factory_reset(
    selection: Selection<'_>,
    backup_dir: &std::path::Path,
) -> ApplyResult<NativeArchive> {
    let session = Session::open_for_write(selection)?;
    let device = session.device();
    let config =
        capture_configuration_on_device(selection, device, |_, _| {}).map_err(not_attempted)?;
    let archive = capture_reset_backup(
        config,
        backup_dir,
        |report| write_lighting_report(device, report),
        || read_lighting_on_device(device),
        || read_picture_on_device(device),
    )?;
    reset_with_backup(
        archive,
        backup_dir,
        |report| {
            std::thread::sleep(std::time::Duration::from_millis(
                protocol::RESET_BEFORE_MS.into(),
            ));
            device.send_setter(report)
        },
        std::thread::sleep,
    )
}

fn capture_reset_backup(
    config: Configuration,
    directory: &std::path::Path,
    mut write_lighting: impl FnMut(&[u8; 64]) -> Result<()>,
    mut read_lighting: impl FnMut() -> Result<Lighting>,
    mut read_picture: impl FnMut() -> Result<Vec<[u8; 3]>>,
) -> ApplyResult<NativeArchive> {
    let original = archive_adapter::encode(&config).map_err(not_attempted)?;
    let mut capture = Capture::new(config).map_err(not_attempted)?;
    let fallback = save_encoded_backup(directory, "before-reset-selection", &original.bytes)
        .map_err(|error| {
            not_attempted(format!(
                "Could not save the backup before selecting picture layers in {}. {error}",
                directory.display()
            ))
        })?;

    let mut selector_started = false;
    let captured = (|| -> Result<()> {
        while let Some(report) = capture.select_report() {
            track_configuration_setter(write_lighting(&report), &mut selector_started)?;
            capture.check_selector(&read_lighting()?)?;
            capture.record(read_picture()?)?;
        }
        Ok(())
    })();

    if selector_started {
        let restore = write_lighting(&capture.restore_report());
        // The setter can return an error after submission, so check the actual
        // lighting even then. Never send the restoration a second time.
        let verified = read_lighting().and_then(|actual| Ok(capture.verify_restore(&actual)?));
        if let Err(error) = verified {
            let mut message = format!("Could not verify original lighting after backup. {error}");
            if let Err(error) = restore {
                message.push_str(&format!(" Lighting restore send failed: {error}."));
            }
            if let Err(error) = captured {
                message.push_str(&format!(" Picture backup stopped: {error}."));
            }
            return Err(ApplyFailure {
                message: format!("{message} Initial backup: {}", fallback.path().display()),
                recovery: Recovery::Failed,
            });
        }
    }

    captured
        .and_then(|()| Ok(capture.finish()?))
        .map_err(|error| ApplyFailure {
            message: format!(
                "Could not capture all picture layers. {error}. Initial backup: {}",
                fallback.path().display(),
            ),
            recovery: if selector_started {
                Recovery::Verified
            } else {
                Recovery::NotAttempted
            },
        })
}

fn reset_with_backup(
    archive: NativeArchive,
    directory: &std::path::Path,
    send: impl FnOnce(&[u8; 65]) -> Result<()>,
    settle: impl FnOnce(std::time::Duration),
) -> ApplyResult<NativeArchive> {
    let backup = save_encoded_backup(directory, "before-factory-reset", &archive.bytes)
        .map_err(|e| not_attempted(format!("Could not save the pre-reset backup. {e}")))?;
    let mut report = [0; 65];
    report[1..].copy_from_slice(&protocol::factory_reset_report());
    let result = send(&report);
    if let Err(error) = &result
        && no_logical_setter_sent(error.as_ref())
    {
        return Err(not_attempted(error));
    }
    settle(std::time::Duration::from_millis(u64::from(
        protocol::RESET_SETTLE_MS,
    )));
    result.map_err(|error| ApplyFailure {
        message: format!("{error}. Pre-reset backup: {}", backup.path().display()),
        recovery: Recovery::Unverified,
    })?;
    Ok(archive)
}

#[derive(Debug)]
enum RecoveryResult {
    Verified(String),
    Failed(
        String,
        Box<byakko_protocol::nia87::configuration::Configuration>,
    ),
    Unverified(String),
}
/// Capture all supported local configuration data without sending setters.
/// One bound handle and lock cover the complete capture. Progress counts
/// completed macro slots out of 50.
pub fn capture_configuration(
    progress: impl FnMut(usize, usize),
) -> Result<byakko_protocol::nia87::configuration::Configuration> {
    capture_selected(Selection::Unique, progress)
}

pub(super) fn capture_selected(
    selection: Selection<'_>,
    progress: impl FnMut(usize, usize),
) -> Result<byakko_protocol::nia87::configuration::Configuration> {
    let session = Session::open_for(selection)?;
    capture_configuration_on_device(selection, session.device(), progress)
}

fn capture_configuration_on_device(
    selection: Selection<'_>,
    device: &Handle,
    mut progress: impl FnMut(usize, usize),
) -> Result<byakko_protocol::nia87::configuration::Configuration> {
    let keymaps = snapshot_on_device(selection, device)?;
    keymaps.identity().validate()?;
    let lighting = read_lighting_on_device(device)?;
    let settings = read_settings_on_device(device)?;
    let picture = read_picture_on_device(device)?;
    let mut macros = Vec::with_capacity(50);
    for slot in 0..50 {
        macros.push(read_macro_on_device(device, slot)?);
        progress(usize::from(slot) + 1, 50);
    }
    let capture = byakko_protocol::nia87::configuration::Configuration {
        keymaps,
        macros,
        lighting,
        picture,
        settings,
    };
    byakko_protocol::nia87::configuration::validate(&capture)?;
    Ok(capture)
}

/// Apply a previously reviewed archive from its cached before-image.
/// The OS lock and HID handle remain owned through validation, backup, writes,
/// complete verification and any recovery attempt. Host capture is never started.
pub fn apply_configuration(
    expected: &byakko_protocol::nia87::configuration::Configuration,
    target: &byakko_protocol::nia87::configuration::Configuration,
    backup_dir: &std::path::Path,
    progress: impl FnMut(&str),
) -> ApplyResult<byakko_protocol::nia87::configuration::Configuration> {
    apply_configuration_selected(Selection::Unique, expected, target, backup_dir, progress)
}

pub(super) fn apply_configuration_selected(
    selection: Selection<'_>,
    expected: &byakko_protocol::nia87::configuration::Configuration,
    target: &byakko_protocol::nia87::configuration::Configuration,
    backup_dir: &std::path::Path,
    mut progress: impl FnMut(&str),
) -> ApplyResult<byakko_protocol::nia87::configuration::Configuration> {
    let plan = crate::nia87::configuration_plan::plan(expected, target).map_err(not_attempted)?;
    // Recovery must be representable before the first setter is sent.
    let reverse =
        crate::nia87::configuration_plan::plan(target, expected).map_err(not_attempted)?;
    if expected == target {
        return Ok(expected.clone());
    }
    let session = Session::open_for_write(selection)?;
    let device = session.device();
    let encoded = byakko_protocol::nia87::configuration::encode(expected).map_err(not_attempted)?;
    let backup =
        save_encoded_backup(backup_dir, "configuration-before", &encoded).map_err(not_attempted)?;
    let stamp = backup.stamp();
    let path = backup.path();
    let mut setter_started = false;
    let mut mismatched_readback = None;
    let result = (|| -> Result<byakko_protocol::nia87::configuration::Configuration> {
        progress("Writing reviewed configuration changes");
        write_configuration_changes(device, expected, target, &plan, &mut setter_started)?;
        progress("Verifying complete configuration");
        let actual = capture_configuration_on_device(selection, device, |_, _| {})?;
        if &actual != target {
            mismatched_readback = Some(actual);
            return Err("Complete configuration readback mismatch".into());
        }
        Ok(actual)
    })();
    match result {
        Ok(actual) => Ok(actual),
        Err(error) => {
            if !setter_started {
                return Err(not_attempted(error));
            }
            progress("Restoring original configuration after failure");
            let restore = recover_configuration(selection, device, target, expected, &reverse);
            let (recovery, detail) = match restore {
                RecoveryResult::Verified(message) => (Recovery::Verified, message),
                RecoveryResult::Failed(message, actual) => (
                    Recovery::Failed,
                    format!(
                        "{message}; {}",
                        retain_readback(
                            &backup_dir
                                .join(format!("configuration-recovery-mismatch-{stamp}.json")),
                            &actual,
                        )
                    ),
                ),
                RecoveryResult::Unverified(message) => (Recovery::Unverified, message),
            };
            // Diagnostic persistence follows recovery and never changes its outcome.
            let evidence = mismatched_readback.map(|actual| {
                retain_readback(
                    &backup_dir.join(format!("configuration-apply-mismatch-{stamp}.json")),
                    &actual,
                )
            });
            Err(ApplyFailure {
                message: format!(
                    "Configuration apply failed: {error}; recovery: {detail}; backup {}{}",
                    path.display(),
                    evidence.map_or_else(String::new, |message| format!("; {message}"))
                ),
                recovery,
            })
        }
    }
}

fn recover_configuration(
    selection: Selection<'_>,
    device: &Handle,
    attempted: &byakko_protocol::nia87::configuration::Configuration,
    original: &byakko_protocol::nia87::configuration::Configuration,
    reverse: &crate::nia87::configuration_plan::ChangeSummary,
) -> RecoveryResult {
    let mut failures = Vec::new();
    let mut attempt = |label: String, result: Result<()>| {
        if let Err(error) = result {
            failures.push(format!("{label}: {error}"));
        }
    };
    // Remove new bindings first, then restore their macro contents. Reread
    // between layers to detect a setter's unexpected effect on the other map.
    for function in [true, false] {
        let observed = match snapshot_on_device(selection, device) {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                attempt(
                    format!("keymap read {function}; recovery limited to planned slots"),
                    Err(error),
                );
                None
            }
        };
        let wanted = if function {
            &original.keymaps.function
        } else {
            &original.keymaps.base
        };
        let attempted_map = if function {
            &attempted.keymaps.function
        } else {
            &attempted.keymaps.base
        };
        let observed_map = observed.as_ref().map(|snapshot| {
            if function {
                snapshot.function.as_slice()
            } else {
                snapshot.base.as_slice()
            }
        });
        let slots = match byakko_protocol::nia87::recovery_keymaps::slots_to_restore(
            observed_map,
            attempted_map,
            wanted,
        ) {
            Ok(slots) => slots,
            Err(error) => {
                attempt(
                    format!("keymap recovery plan {function}"),
                    Err(error.into()),
                );
                continue;
            }
        };
        for slot in slots {
            attempt(
                format!("key {function}/{slot}"),
                write_binding(device, function, 0, slot, wanted[slot]),
            );
        }
    }
    for &slot in &reverse.macro_slots {
        attempt(
            format!("macro {slot}"),
            write_macro_bytes(device, slot, &original.macros[usize::from(slot)]),
        );
    }
    for slot in 0..126 {
        if attempted.picture[slot] != original.picture[slot] {
            let result = (|| -> Result<()> {
                let report = byakko_protocol::nia87::lighting::per_key_color_report(
                    0,
                    slot as u8,
                    original.picture[slot],
                )?;
                let mut host = [0u8; 65];
                host[1..].copy_from_slice(&report);
                device.send_setter(&host)?;
                std::thread::sleep(pacing::ARCHIVE_PICTURE_KEY);
                Ok(())
            })();
            attempt(format!("picture {slot}"), result);
        }
    }
    for &setting in &reverse.settings {
        let result = (|| -> Result<()> {
            let report = if matches!(
                setting,
                byakko_protocol::nia87::settings::Setting::Backlight(_)
            ) {
                byakko_protocol::nia87::settings::backlight_write_report(
                    original
                        .settings
                        .raw_reply(0x86)
                        .expect("validated options"),
                )?
            } else {
                byakko_protocol::nia87::settings::write_report(setting)?
            };
            let mut host = [0u8; 65];
            host[1..].copy_from_slice(&report);
            device.send_setter(&host)?;
            std::thread::sleep(pacing::SETTING_SETTER);
            Ok(())
        })();
        attempt(format!("setting {setting:?}"), result);
    }
    if reverse.lighting {
        attempt(
            "lighting".into(),
            write_lighting_report(device, &lighting_restore_report(&original.lighting)),
        );
    }
    // A transient write error may still have delivered its packet. Only full
    // readback establishes recovery; do not skip it after an individual error.
    let first =
        capture_configuration_on_device(selection, device, |_, _| {}).map_err(|e| e.to_string());
    let verified = crate::nia87::recovery_verification::verify(original, first, || {
        // An aborted Windows feature request can leave this handle unusable.
        // Reopen only for readback under the same lock, never to retry setters.
        let (_, fresh) = selection.open().map_err(|e| e.to_string())?;
        capture_configuration_on_device(selection, &fresh, |_, _| {}).map_err(|e| e.to_string())
    });
    let section_failures = failures.join("; ");
    match verified {
        Ok(()) => RecoveryResult::Verified(if section_failures.is_empty() {
            "original configuration verified".into()
        } else {
            format!("original configuration verified after section errors: {section_failures}")
        }),
        Err(crate::nia87::recovery_verification::VerificationFailure::Mismatch {
            actual, ..
        }) => RecoveryResult::Failed(
            format!(
                "original configuration readback mismatched; section failures: {section_failures}"
            ),
            actual,
        ),
        Err(
            error @ crate::nia87::recovery_verification::VerificationFailure::Unreadable { .. },
        ) => RecoveryResult::Unverified(format!("{error}; section failures: {section_failures}")),
    }
}

/// Best-effort evidence from an existing complete read; never perform device I/O.
fn retain_readback(
    path: &std::path::Path,
    actual: &byakko_protocol::nia87::configuration::Configuration,
) -> String {
    match crate::nia87::configuration::save_new(path, actual) {
        Ok(()) => format!("mismatched readback saved to {}", path.display()),
        Err(error) => format!(
            "could not save mismatched readback to {}: {error}",
            path.display()
        ),
    }
}

fn track_configuration_setter(result: Result<()>, setter_started: &mut bool) -> Result<()> {
    match result {
        Ok(()) => {
            *setter_started = true;
            Ok(())
        }
        Err(error) => {
            if !no_logical_setter_sent(error.as_ref()) {
                *setter_started = true;
            }
            Err(error)
        }
    }
}

fn write_configuration_changes(
    device: &Handle,
    before: &byakko_protocol::nia87::configuration::Configuration,
    target: &byakko_protocol::nia87::configuration::Configuration,
    plan: &crate::nia87::configuration_plan::ChangeSummary,
    setter_started: &mut bool,
) -> Result<()> {
    // Macro contents precede the key bindings that refer to them.
    for &slot in &plan.macro_slots {
        track_configuration_setter(
            write_macro_bytes(device, slot, &target.macros[usize::from(slot)]),
            setter_started,
        )?;
    }
    for function in [false, true] {
        let prior = &before.keymaps;
        let (old, new) = if function {
            (&prior.function, &target.keymaps.function)
        } else {
            (&prior.base, &target.keymaps.base)
        };
        for slot in 0..126 {
            if old[slot] != new[slot] {
                track_configuration_setter(
                    write_binding(device, function, 0, slot, new[slot]),
                    setter_started,
                )?;
            }
        }
    }
    if plan.picture_keys > 0 {
        for slot in 0..126 {
            if before.picture[slot] != target.picture[slot] {
                let report = byakko_protocol::nia87::lighting::per_key_color_report(
                    0,
                    slot as u8,
                    target.picture[slot],
                )?;
                let mut host = [0u8; 65];
                host[1..].copy_from_slice(&report);
                track_configuration_setter(device.send_setter(&host), setter_started)?;
                std::thread::sleep(pacing::ARCHIVE_PICTURE_KEY);
            }
        }
    }
    for &setting in &plan.settings {
        let report = if matches!(
            setting,
            byakko_protocol::nia87::settings::Setting::Backlight(_)
        ) {
            byakko_protocol::nia87::settings::backlight_write_report(
                target.settings.raw_reply(0x86).expect("validated options"),
            )?
        } else {
            byakko_protocol::nia87::settings::write_report(setting)?
        };
        let mut host = [0u8; 65];
        host[1..].copy_from_slice(&report);
        track_configuration_setter(device.send_setter(&host), setter_started)?;
        std::thread::sleep(pacing::SETTING_SETTER);
    }
    if plan.lighting {
        track_configuration_setter(
            write_lighting_report(device, &lighting_restore_report(&target.lighting)),
            setter_started,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod evidence_tests {
    use super::{apply_configuration, retain_readback};
    use crate::nia87::configuration;
    use byakko_core::contract::Recovery;

    #[test]
    fn invalid_configuration_is_a_typed_prewrite_failure_without_device_or_backup_work() {
        let expected = configuration::tests::example();
        let mut invalid = expected.clone();
        invalid.macros.pop();
        let mut progress = Vec::new();
        let failure = apply_configuration(
            &expected,
            &invalid,
            std::path::Path::new("unused-configuration-backups"),
            |message| progress.push(message.to_owned()),
        )
        .unwrap_err();
        assert_eq!(failure.recovery, Recovery::NotAttempted);
        assert!(!failure.message.is_empty());
        assert!(progress.is_empty());
    }

    #[test]
    fn unchanged_configuration_returns_cached_value_before_any_device_or_backup_work() {
        let expected = configuration::tests::example();
        let mut progress = Vec::new();
        let actual = apply_configuration(
            &expected,
            &expected,
            std::path::Path::new("unused-configuration-backups"),
            |message| progress.push(message.to_owned()),
        )
        .unwrap();
        assert_eq!(actual, expected);
        assert!(progress.is_empty());
    }

    #[test]
    fn archive_first_receiver_rejection_does_not_claim_a_setter_started() {
        use super::super::transport::SetterNotAttempted;
        use byakko_protocol::nia87::receiver::RelayError;
        let mut started = false;
        let rejected = || -> super::Result<()> {
            Err(Box::new(SetterNotAttempted::new(
                RelayError::KeyboardOffline.into(),
            )))
        };
        super::track_configuration_setter(rejected(), &mut started).unwrap_err();
        assert!(!started);
        super::track_configuration_setter(Ok(()), &mut started).unwrap();
        super::track_configuration_setter(rejected(), &mut started).unwrap_err();
        assert!(started);

        let mut uncertain = false;
        super::track_configuration_setter(
            Err("logical send failed after submission".into()),
            &mut uncertain,
        )
        .unwrap_err();
        assert!(uncertain);
    }

    #[test]
    fn retains_complete_readback_without_overwriting_existing_evidence() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "byakko-readback-evidence-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("mismatch.json");
        let actual = configuration::tests::example();
        assert!(retain_readback(&path, &actual).starts_with("mismatched readback saved to "));
        assert_eq!(configuration::load(&path).unwrap(), actual);

        let mut another = actual.clone();
        another.macros[0][0] ^= 0xff;
        let error = retain_readback(&path, &another);
        assert!(error.starts_with("could not save mismatched readback to "));
        assert!(error.contains(&path.display().to_string()));
        assert_eq!(configuration::load(&path).unwrap(), actual);

        // Diagnostic persistence failure is reported as detail, not propagated
        // into the already determined recovery outcome.
        let missing_parent = directory.join("missing/mismatch.json");
        assert!(
            retain_readback(&missing_parent, &actual)
                .starts_with("could not save mismatched readback to ")
        );
    }
}

#[cfg(test)]
mod reset_tests {
    use super::{Lighting, archive_adapter, capture_reset_backup, reset_with_backup};
    use byakko_core::{contract::Recovery, model::archive::NativeArchive};
    use byakko_protocol::nia87::configuration::{Configuration, decode_reset};
    use std::{
        cell::{Cell, RefCell},
        fs,
        path::{Path, PathBuf},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    fn scratch_directory() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("byakko-reset-test-{}-{stamp}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        directory
    }

    fn archive() -> NativeArchive {
        let mut original = picture_fixture();
        original.keymaps.function[0] = [0x0a, 0x0d, 0, 0];
        original.keymaps.base[91] = [0, 0, 0x48, 0];
        original.picture[91] = [9, 47, 81];
        let mut capture = super::Capture::new(original.clone()).unwrap();
        for index in 0..3 {
            let report = capture.select_report().unwrap();
            capture.check_selector(&reply_to_setter(report)).unwrap();
            capture.record(vec![[index, 1, 2]; 128]).unwrap();
        }
        capture.verify_restore(&original.lighting).unwrap();
        capture.finish().unwrap()
    }

    fn saved_backup(directory: &Path, expected: &NativeArchive) -> PathBuf {
        saved_section(directory, "before-factory-reset-", expected)
    }

    fn saved_section(directory: &Path, prefix: &str, expected: &NativeArchive) -> PathBuf {
        let mut files = fs::read_dir(directory).unwrap();
        let path = files.next().unwrap().unwrap().path();
        assert!(files.next().is_none());
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(prefix)
        );
        assert_eq!(fs::read(&path).unwrap(), expected.bytes);
        path
    }

    fn picture_fixture() -> Configuration {
        let mut config = crate::nia87::configuration::tests::example();
        let mut raw = [0; 64];
        raw[..8].copy_from_slice(&[0x87, 19, 2, 2, 8, 250, 255, 250]);
        config.lighting = Lighting::decode(&raw).unwrap();
        config
    }

    fn reply_to_setter(report: [u8; 64]) -> Lighting {
        let mut raw = [0; 64];
        raw[0] = 0x87;
        raw[1..8].copy_from_slice(&report[1..8]);
        Lighting::decode(&raw).unwrap()
    }

    #[test]
    fn layer_backup_confirms_each_selector_and_restores_before_returning() {
        let directory = scratch_directory();
        let original = picture_fixture();
        let initial = archive_adapter::encode(&original).unwrap();
        let last = Cell::new([0; 64]);
        let events = RefCell::new(Vec::new());
        let complete = capture_reset_backup(
            original.clone(),
            &directory,
            |report| {
                let selector = (report[1], report[4] >> 4);
                events.borrow_mut().push(("set", selector));
                assert_eq!(report[0], 0x07);
                assert_eq!(report[3], 2);
                saved_section(&directory, "before-reset-selection-", &initial);
                last.set(*report);
                Ok(())
            },
            || {
                let report = last.get();
                events
                    .borrow_mut()
                    .push(("read", (report[1], report[4] >> 4)));
                Ok(reply_to_setter(report))
            },
            || {
                let report = last.get();
                events
                    .borrow_mut()
                    .push(("picture", (report[1], report[4] >> 4)));
                Ok(vec![[1, report[4] >> 4, 5]; 128])
            },
        )
        .unwrap();
        assert_eq!(
            events.into_inner(),
            [
                ("set", (13, 0)),
                ("read", (13, 0)),
                ("picture", (13, 0)),
                ("set", (13, 1)),
                ("read", (13, 1)),
                ("picture", (13, 1)),
                ("set", (13, 2)),
                ("read", (13, 2)),
                ("picture", (13, 2)),
                ("set", (19, 0)),
                ("read", (19, 0)),
            ]
        );
        assert_eq!(complete.format_id, "byakko-configuration-v2");
        let (config, layers) = decode_reset(&complete.bytes).unwrap();
        assert_eq!(config, original);
        for (layer, colors) in layers.iter().enumerate() {
            assert_eq!(colors, &vec![[1, layer as u8, 5]; 128]);
        }
        fs::remove_file(saved_section(
            &directory,
            "before-reset-selection-",
            &initial,
        ))
        .unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn fallback_backup_failure_prevents_switching_picture_layers() {
        let directory = scratch_directory();
        let blocker = directory.join("regular-file");
        fs::write(&blocker, b"existing file").unwrap();
        let error = capture_reset_backup(
            picture_fixture(),
            &blocker,
            |_| panic!("must back up the original selector before a lighting write"),
            || panic!("must back up the original selector before a lighting read"),
            || panic!("must back up the original selector before a picture read"),
        )
        .unwrap_err();
        assert_eq!(error.recovery, Recovery::NotAttempted);
        assert_eq!(fs::read(&blocker).unwrap(), b"existing file");
        fs::remove_file(blocker).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn selector_mismatch_skips_picture_read_and_restores_once() {
        for restore_matches in [true, false] {
            let directory = scratch_directory();
            let original = picture_fixture();
            let initial = archive_adapter::encode(&original).unwrap();
            let last = Cell::new([0; 64]);
            let events = RefCell::new(Vec::new());
            let error = capture_reset_backup(
                original.clone(),
                &directory,
                |report| {
                    events.borrow_mut().push(("set", report[1]));
                    last.set(*report);
                    Ok(())
                },
                || {
                    let report = last.get();
                    events.borrow_mut().push(("read", report[1]));
                    if report[1] == 19 && !restore_matches {
                        return Ok(reply_to_setter([0; 64]));
                    }
                    Ok(original.lighting.clone())
                },
                || panic!("the selected layer was not verified"),
            )
            .unwrap_err();
            assert_eq!(
                events.into_inner(),
                [("set", 13), ("read", 13), ("set", 19), ("read", 19)]
            );
            assert_eq!(
                error.recovery,
                if restore_matches {
                    Recovery::Verified
                } else {
                    Recovery::Failed
                }
            );
            let backup = saved_section(&directory, "before-reset-selection-", &initial);
            assert!(error.message.contains(&backup.display().to_string()));
            fs::remove_file(backup).unwrap();
            fs::remove_dir(directory).unwrap();
        }
    }

    #[test]
    fn first_selector_send_failure_restores_only_when_it_may_have_run() {
        use super::super::transport::SetterNotAttempted;
        use byakko_protocol::nia87::receiver::RelayError;

        for attempted in [true, false] {
            let directory = scratch_directory();
            let original = picture_fixture();
            let initial = archive_adapter::encode(&original).unwrap();
            let writes = RefCell::new(Vec::new());
            let read = Cell::new(false);
            let error = capture_reset_backup(
                original.clone(),
                &directory,
                |report| {
                    writes.borrow_mut().push(report[1]);
                    match report[1] {
                        13 if attempted => Err("selector send failed after submission".into()),
                        13 => Err(Box::new(SetterNotAttempted::new(
                            RelayError::KeyboardOffline.into(),
                        ))),
                        19 => Err("restoration transport report uncertain".into()),
                        _ => panic!("unexpected lighting effect"),
                    }
                },
                || {
                    assert!(!read.replace(true));
                    Ok(original.lighting.clone())
                },
                || panic!("failed selector submission cannot precede a picture read"),
            )
            .unwrap_err();
            if attempted {
                assert_eq!(writes.into_inner(), [13, 19]);
                assert!(read.get());
                assert_eq!(error.recovery, Recovery::Verified);
            } else {
                assert_eq!(writes.into_inner(), [13]);
                assert!(!read.get());
                assert_eq!(error.recovery, Recovery::NotAttempted);
            }
            fs::remove_file(saved_section(
                &directory,
                "before-reset-selection-",
                &initial,
            ))
            .unwrap();
            fs::remove_dir(directory).unwrap();
        }
    }

    #[test]
    fn persists_exact_before_image_then_sends_once_and_waits() {
        let directory = scratch_directory();
        let original = archive();
        let sent = Cell::new(false);
        let settled = Cell::new(false);
        let returned = reset_with_backup(
            original.clone(),
            &directory,
            |report| {
                saved_backup(&directory, &original);
                let mut expected = [0; 65];
                expected[1] = 0x02;
                expected[8] = 0xfd;
                assert_eq!(report, &expected);
                assert!(!sent.replace(true));
                Ok(())
            },
            |delay| {
                assert!(sent.get());
                assert!(!settled.replace(true));
                assert_eq!(delay, Duration::from_secs(2));
            },
        )
        .unwrap();
        assert!(settled.get());
        assert_eq!(returned, original);
        fs::remove_file(saved_backup(&directory, &original)).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn backup_failure_prevents_reset_and_settle() {
        let directory = scratch_directory();
        let blocker = directory.join("regular-file");
        fs::write(&blocker, b"existing file").unwrap();
        let error = reset_with_backup(
            archive(),
            &blocker,
            |_| panic!("must persist the before-image before sending a reset"),
            |_| panic!("must send a reset before settling"),
        )
        .unwrap_err();
        assert_eq!(error.recovery, Recovery::NotAttempted);
        assert!(
            error
                .message
                .contains("Could not save the pre-reset backup")
        );
        assert_eq!(fs::read(&blocker).unwrap(), b"existing file");
        fs::remove_file(blocker).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn uncertain_send_waits_and_keeps_the_before_image_without_retrying() {
        let directory = scratch_directory();
        let original = archive();
        let sent = Cell::new(false);
        let settled = Cell::new(false);
        let error = reset_with_backup(
            original.clone(),
            &directory,
            |_| {
                assert!(!sent.replace(true));
                Err("feature send failed after submission".into())
            },
            |delay| {
                assert!(sent.get());
                assert!(!settled.replace(true));
                assert_eq!(delay, Duration::from_secs(2));
            },
        )
        .unwrap_err();
        let backup_path = saved_backup(&directory, &original);
        assert!(settled.get());
        assert_eq!(error.recovery, Recovery::Unverified);
        assert!(
            error
                .message
                .contains("feature send failed after submission")
        );
        assert!(error.message.contains(&backup_path.display().to_string()));
        fs::remove_file(backup_path).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn receiver_rejection_before_submission_does_not_settle() {
        use super::super::transport::SetterNotAttempted;
        use byakko_protocol::nia87::receiver::RelayError;

        let directory = scratch_directory();
        let original = archive();
        let error = reset_with_backup(
            original.clone(),
            &directory,
            |_| {
                Err(Box::new(SetterNotAttempted::new(
                    RelayError::KeyboardOffline.into(),
                )))
            },
            |_| panic!("an offline receiver did not submit a reset"),
        )
        .unwrap_err();
        assert_eq!(error.recovery, Recovery::NotAttempted);
        fs::remove_file(saved_backup(&directory, &original)).unwrap();
        fs::remove_dir(directory).unwrap();
    }
}
