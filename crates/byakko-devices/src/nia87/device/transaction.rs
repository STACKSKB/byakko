//! Shared durable backup and guarded apply sequence for Nia87 feature writes.
//!
//! The caller owns the session lock and HID handle. In particular, a failed
//! write restores through that same selected collection; this helper never
//! substitutes another keyboard. Feature-specific reads, comparisons, and
//! recovery plans remain in their feature modules.
use super::Result;
use super::apply_error::{ApplyResult, RestoreFailure, RestoreResult, not_attempted};
use super::transport::SetterNotAttempted;
use serde::Serialize;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Observed firmware 0100 pacing. These delays separate HID requests, not UI
/// edits. Change them only with capture or physical acceptance evidence.
pub(super) mod pacing {
    use super::Duration;

    /// Mixed base/Fn writes crossed maps at 100 ms; 1 s passed write/restore.
    pub const KEYMAP_SETTER: Duration = Duration::from_secs(1);
    /// Five fixed macro pages, with a separate flash-settle period afterward.
    pub const MACRO_PAGE: Duration = Duration::from_millis(30);
    /// A 1 s wait returned an old first page with new later pages; 2 s passed
    /// all nine boundary write/readbacks on Windows (2026-09-26).
    pub const MACRO_SETTLE: Duration = Duration::from_secs(2);
    /// The captured official picture upload schedules two 10 ms waits per page.
    pub const PICTURE_PAGE: Duration = Duration::from_millis(20);
    /// Developer archive restore uses individual per-key color reports.
    pub const ARCHIVE_PICTURE_KEY: Duration = Duration::from_millis(100);
    /// Scalar and global LED setters have known 500 ms settling intervals.
    pub const SETTING_SETTER: Duration = Duration::from_millis(500);
    pub const LIGHTING_SETTER: Duration = Duration::from_millis(500);
}

pub(super) struct DurableBackup {
    path: PathBuf,
    stamp: u128,
}

impl DurableBackup {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stamp(&self) -> u128 {
        self.stamp
    }
}

/// Create a fresh backup and sync it before returning a transaction token.
/// Callers supply only the bytes or serialization; file creation and durability
/// cannot be skipped by a feature implementation.
pub(super) fn save_custom_backup(
    directory: &Path,
    stem: &str,
    write: impl FnOnce(&mut std::fs::File) -> Result<()>,
) -> Result<DurableBackup> {
    crate::storage::create_dir_all_durable(directory)?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let path = directory.join(format!("{stem}-{stamp}.json"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    write(&mut file)?;
    file.sync_all()?;
    #[cfg(target_os = "linux")]
    crate::storage::sync_directory(directory)?;
    Ok(DurableBackup { path, stamp })
}

pub(super) fn save_json_backup<T: Serialize + ?Sized>(
    directory: &Path,
    stem: &str,
    before: &T,
) -> Result<DurableBackup> {
    save_custom_backup(directory, stem, |file| {
        serde_json::to_writer_pretty(file, before)?;
        Ok(())
    })
}

pub(super) fn save_encoded_backup(
    directory: &Path,
    stem: &str,
    encoded: &[u8],
) -> Result<DurableBackup> {
    save_custom_backup(directory, stem, |file| {
        file.write_all(encoded)?;
        Ok(())
    })
}

/// A later page may fail before its own logical send while an earlier setter
/// has already changed the device. Keep that progress typed for recovery.
#[derive(Debug)]
struct EarlierSetterSent {
    source: Box<dyn std::error::Error + Send + Sync>,
}

impl fmt::Display for EarlierSetterSent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.source, f)
    }
}

impl std::error::Error for EarlierSetterSent {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

pub(super) fn after_prior_setter(
    error: Box<dyn std::error::Error + Send + Sync>,
    prior_sent: bool,
) -> Box<dyn std::error::Error + Send + Sync> {
    if prior_sent {
        Box::new(EarlierSetterSent { source: error })
    } else {
        error
    }
}

pub(super) fn no_logical_setter_sent(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(cause) = current {
        if cause.is::<EarlierSetterSent>() {
            return false;
        }
        if cause.is::<SetterNotAttempted>() {
            return true;
        }
        current = cause.source();
    }
    false
}

/// Run the feature's setter and single verification, then its precise
/// restoration plan on failure. The backup must already be durable. The
/// feature supplies its existing error formatter to retain recovery wording.
pub(super) fn apply_with_recovery<T>(
    backup: &DurableBackup,
    apply: impl FnOnce() -> Result<T>,
    restore: impl FnOnce() -> RestoreResult,
    error: fn(&dyn fmt::Display, RestoreResult, &Path) -> byakko_core::contract::ApplyFailure,
) -> ApplyResult<T> {
    match apply() {
        Ok(value) => Ok(value),
        Err(cause) => {
            if no_logical_setter_sent(cause.as_ref()) {
                return Err(not_attempted(format!(
                    "{cause}; backup {}",
                    backup.path().display()
                )));
            }
            let recovery = restore();
            Err(error(cause.as_ref(), recovery, backup.path()))
        }
    }
}

/// For features with a direct before/after setter, keep the ordered write,
/// complete readback, comparison, and verified restore in one place.
pub(super) struct VerifiedStep<W, M> {
    pub write: W,
    pub matches: M,
    pub mismatch: &'static str,
}

pub(super) fn apply_roundtrip<T, TW, TM, BW, BM>(
    backup: &DurableBackup,
    target: VerifiedStep<TW, TM>,
    before: VerifiedStep<BW, BM>,
    read: impl Fn() -> Result<T>,
    error: fn(&dyn fmt::Display, RestoreResult, &Path) -> byakko_core::contract::ApplyFailure,
) -> ApplyResult<T>
where
    TW: FnOnce() -> Result<()>,
    TM: Fn(&T) -> bool,
    BW: FnOnce() -> Result<()>,
    BM: Fn(&T) -> bool,
{
    apply_with_recovery(
        backup,
        || {
            (target.write)()?;
            let actual = read()?;
            if (target.matches)(&actual) {
                Ok(actual)
            } else {
                Err(target.mismatch.into())
            }
        },
        || {
            (before.write)().map_err(RestoreFailure::from)?;
            if (before.matches)(&read().map_err(RestoreFailure::from)?) {
                Ok(())
            } else {
                Err(RestoreFailure::Mismatch(before.mismatch))
            }
        },
        error,
    )
}

#[cfg(test)]
mod tests {
    use super::super::apply_error::{RestoreFailure, macro_apply_error, not_attempted};
    use super::*;
    use byakko_core::contract::Recovery;

    #[test]
    fn restoration_reports_mismatch_separately_from_write_and_read_failures() {
        let backup = DurableBackup {
            path: "before.json".into(),
            stamp: 1,
        };
        for (fault, expected, expected_steps) in [
            ("write", Recovery::Unverified, vec!["apply", "restore"]),
            (
                "read",
                Recovery::Unverified,
                vec!["apply", "restore", "read"],
            ),
            (
                "mismatch",
                Recovery::Failed,
                vec!["apply", "restore", "read"],
            ),
        ] {
            let steps = std::cell::RefCell::new(Vec::new());
            let failure = apply_roundtrip(
                &backup,
                VerifiedStep {
                    write: || {
                        steps.borrow_mut().push("apply");
                        Err("apply transport failed".into())
                    },
                    matches: |_: &u8| true,
                    mismatch: "apply mismatch",
                },
                VerifiedStep {
                    write: || {
                        steps.borrow_mut().push("restore");
                        if fault == "write" {
                            Err("restore transport failed".into())
                        } else {
                            Ok(())
                        }
                    },
                    matches: |_: &u8| false,
                    mismatch: "restore mismatch",
                },
                || {
                    steps.borrow_mut().push("read");
                    if fault == "read" {
                        Err("restore read failed".into())
                    } else {
                        Ok(0)
                    }
                },
                macro_apply_error,
            )
            .unwrap_err();
            assert_eq!(failure.recovery, expected);
            assert_eq!(*steps.borrow(), expected_steps);
        }
    }

    #[test]
    fn verified_path_never_restores_and_failure_preserves_recovery_status() {
        let backup = DurableBackup {
            path: "before.json".into(),
            stamp: 1,
        };
        let mut restored = false;
        let value = apply_with_recovery(
            &backup,
            || Ok(42),
            || {
                restored = true;
                Ok(())
            },
            macro_apply_error,
        )
        .unwrap();
        assert_eq!(value, 42);
        assert!(!restored);

        for (restore, expected) in [
            (Ok(()), Recovery::Verified),
            (
                Err(RestoreFailure::Mismatch("restore readback mismatch")),
                Recovery::Failed,
            ),
            (
                Err(RestoreFailure::Unverified("restore read failed".into())),
                Recovery::Unverified,
            ),
        ] {
            let failure = apply_with_recovery::<()>(
                &backup,
                || Err("readback mismatch".into()),
                || restore,
                macro_apply_error,
            )
            .unwrap_err();
            assert_eq!(failure.recovery, expected);
            assert!(failure.message.contains("readback mismatch"));
            assert!(failure.message.contains("before.json"));
        }
    }

    #[test]
    fn receiver_rejection_before_first_setter_skips_restore_but_later_page_recovers() {
        use byakko_protocol::nia87::receiver::RelayError;
        let backup = DurableBackup {
            path: "before.json".into(),
            stamp: 1,
        };
        for (prior_sent, expected) in [(false, Recovery::NotAttempted), (true, Recovery::Verified)]
        {
            let mut restored = false;
            let failure = apply_with_recovery::<()>(
                &backup,
                || {
                    let rejected =
                        Box::new(SetterNotAttempted::new(RelayError::KeyboardOffline.into()));
                    Err(after_prior_setter(rejected, prior_sent))
                },
                || {
                    restored = true;
                    Ok(())
                },
                macro_apply_error,
            )
            .unwrap_err();
            assert_eq!(failure.recovery, expected);
            assert_eq!(restored, prior_sent);
            assert!(failure.message.contains("before.json"));
        }

        let mut restored = false;
        let failure = apply_with_recovery::<()>(
            &backup,
            || Err("logical send failed after submission".into()),
            || {
                restored = true;
                Ok(())
            },
            macro_apply_error,
        )
        .unwrap_err();
        assert_eq!(failure.recovery, Recovery::Verified);
        assert!(restored, "uncertain logical sends still require recovery");
    }

    #[test]
    fn backup_error_stops_before_setter() {
        let mut setter_called = false;
        let transaction = (|| -> ApplyResult<()> {
            let backup = save_custom_backup(
                &std::env::current_exe().map_err(not_attempted)?,
                "unused",
                |_| Err("backup storage failed".into()),
            )
            .map_err(not_attempted)?;
            apply_with_recovery(
                &backup,
                || {
                    setter_called = true;
                    Ok(())
                },
                || Ok(()),
                macro_apply_error,
            )
        })();
        assert!(!transaction.unwrap_err().to_string().is_empty());
        assert!(!setter_called);
    }

    #[test]
    fn appearance_created_directory_then_nested_backup_returns_token() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("byakko-backup-{}-{stamp}", std::process::id()));
        crate::storage::appearance::save(&root, &Default::default()).unwrap();
        let directory = root.join("new-parent").join("new-backups");

        let backup = save_encoded_backup(&directory, "before", b"original bytes").unwrap();
        assert_eq!(backup.path().parent(), Some(directory.as_path()));
        assert_eq!(std::fs::read(backup.path()).unwrap(), b"original bytes");

        let existing_directory_backup =
            save_encoded_backup(&directory, "another-before", b"other bytes").unwrap();
        assert_eq!(
            std::fs::read(existing_directory_backup.path()).unwrap(),
            b"other bytes"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn roundtrip_reads_once_and_verifies_recovery_after_mismatch_or_read_error() {
        let backup = DurableBackup {
            path: "before.json".into(),
            stamp: 1,
        };
        let steps = std::cell::RefCell::new(Vec::new());
        let reads = std::cell::Cell::new(0);
        let actual = apply_roundtrip(
            &backup,
            VerifiedStep {
                write: || {
                    steps.borrow_mut().push("write target");
                    Ok(())
                },
                matches: |value: &i32| *value == 2,
                mismatch: "mismatch",
            },
            VerifiedStep {
                write: || {
                    steps.borrow_mut().push("restore");
                    Ok(())
                },
                matches: |value: &i32| *value == 1,
                mismatch: "restore mismatch",
            },
            || {
                steps.borrow_mut().push("read");
                reads.set(reads.get() + 1);
                Ok(2)
            },
            macro_apply_error,
        )
        .unwrap();
        assert_eq!(actual, 2);
        assert_eq!(reads.get(), 1);
        assert_eq!(*steps.borrow(), ["write target", "read"]);

        for read_error in [false, true] {
            steps.borrow_mut().clear();
            reads.set(0);
            let failure = apply_roundtrip(
                &backup,
                VerifiedStep {
                    write: || {
                        steps.borrow_mut().push("write target");
                        Ok(())
                    },
                    matches: |value: &i32| *value == 2,
                    mismatch: "mismatch",
                },
                VerifiedStep {
                    write: || {
                        steps.borrow_mut().push("restore");
                        Ok(())
                    },
                    matches: |value: &i32| *value == 1,
                    mismatch: "restore mismatch",
                },
                || {
                    steps.borrow_mut().push("read");
                    reads.set(reads.get() + 1);
                    if reads.get() == 1 && read_error {
                        Err("read failed".into())
                    } else if reads.get() == 1 {
                        Ok(0)
                    } else {
                        Ok(1)
                    }
                },
                macro_apply_error,
            )
            .unwrap_err();
            assert_eq!(failure.recovery, Recovery::Verified);
            assert!(failure.message.contains(if read_error {
                "read failed"
            } else {
                "mismatch"
            }));
            assert_eq!(reads.get(), 2);
            assert_eq!(*steps.borrow(), ["write target", "read", "restore", "read"]);
        }
    }
}
