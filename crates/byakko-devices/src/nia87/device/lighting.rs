use super::apply_error::{ApplyResult, lighting_apply_error, not_attempted};
use super::transaction::{
    DurableBackup, VerifiedStep, apply_roundtrip, no_logical_setter_sent, pacing, save_json_backup,
};
use super::*;
use byakko_core::contract::{ApplyFailure, Recovery};
use byakko_protocol::nia87::board::FirmwareProfile;
use byakko_protocol::nia87::host_adapter::{
    lighting_matches_report, lighting_restore_report, submitted_lighting,
};
use byakko_protocol::nia87::host_lighting::Frame;
use byakko_protocol::nia87::lighting::Lighting;
use std::time::Duration;

/// Read one raw-preserving global-lighting response.
pub fn read_lighting() -> Result<byakko_protocol::nia87::lighting::Lighting> {
    read_lighting_with(Selection::Unique)
}

pub(super) fn read_lighting_with(
    selection: Selection<'_>,
) -> Result<byakko_protocol::nia87::lighting::Lighting> {
    let session = Session::open_for(selection)?;
    read_lighting_on_device(session.device())
}

/// Exclusive host-lighting session. The lock covers setup, every frame, and
/// restoration. Explicit finish reports restoration errors to the caller.
pub struct HostLightingSession {
    session: Session,
    link: HostLink,
    saved: byakko_protocol::nia87::lighting::Lighting,
    active: byakko_protocol::nia87::lighting::Lighting,
    backups: std::path::PathBuf,
    finished: bool,
}

pub(super) enum HostLink {
    Wired,
    Receiver,
    Bluetooth,
}

impl HostLink {
    fn send(
        &self,
        frame: Frame,
        mut send: impl FnMut(&[u8; 64]) -> Result<()>,
        wait: impl FnOnce(Duration),
    ) -> Result<()> {
        let payload = match self {
            Self::Wired => frame.wired(),
            Self::Bluetooth => frame.bluetooth(),
            Self::Receiver => {
                let (length, payload) = frame.receiver();
                send(&length)?;
                wait(Duration::from_millis(10));
                payload
            }
        };
        send(&payload)
    }
}

#[derive(Clone, Copy)]
enum CompletionPolicy {
    VerifiedReadback,
    TransportAccepted,
}

impl CompletionPolicy {
    fn can_use_cache(
        self,
        expected: &byakko_protocol::nia87::lighting::Lighting,
        target: &[u8; 64],
    ) -> bool {
        // A cached value cannot verify host startup.
        matches!(self, Self::TransportAccepted)
            && lighting_matches_report(expected, target, expected)
    }
}

impl HostLightingSession {
    pub(super) fn start_mode_with(
        selection: Selection<'_>,
        expected: &byakko_protocol::nia87::lighting::Lighting,
        desired: &byakko_protocol::nia87::lighting::LightingSetting,
        backups: &std::path::Path,
    ) -> ApplyResult<Self> {
        if !matches!(desired.effect_id, 20..=22) {
            return Err(not_attempted("Host lighting requires screen or music mode"));
        }
        let link = selection.host_link();
        let session = Session::open_for_write(selection)?;
        let active = apply_lighting_on_device(
            session.device(),
            expected,
            desired,
            backups,
            CompletionPolicy::VerifiedReadback,
        )?;
        Ok(Self {
            session,
            link,
            saved: expected.clone(),
            active,
            backups: backups.to_owned(),
            finished: false,
        })
    }

    pub fn update_parameters(
        &mut self,
        setting: &byakko_protocol::nia87::lighting::LightingSetting,
    ) -> Result<()> {
        if setting.effect_id != self.active.effect_id() || !matches!(setting.effect_id, 20 | 22) {
            return Err("Parameter update must retain the active music mode".into());
        }
        let report = byakko_protocol::nia87::lighting::write_report(setting)?;
        let submitted = submitted_lighting(&self.active, &report)?;
        write_lighting_report(self.session.device(), &report)?;
        self.active = submitted;
        Ok(())
    }
    pub fn send_color(&self, rgb: [u8; 3]) -> Result<()> {
        if self.active.effect_id() != 21 {
            return Err("Screen frame requires screen mode".into());
        }
        self.send_frame(Frame::Screen(rgb))
    }

    pub fn send_music(&self, bands: [u8; 32]) -> Result<()> {
        if !matches!(self.active.effect_id(), 20 | 22) {
            return Err("Music frame requires music mode".into());
        }
        self.send_frame(Frame::Music(bands))
    }

    fn send_frame(&self, frame: Frame) -> Result<()> {
        let device = self.session.device();
        self.link.send(
            frame,
            |payload| match device {
                Handle::Bluetooth(radio) => crate::nia87::bluetooth::send_frame(
                    payload,
                    |report| radio.write_report(report),
                    |wait| radio.read_report(wait),
                ),
                Handle::Usb(_) => device.send_setter(&transport::host_report(*payload)),
            },
            std::thread::sleep,
        )
    }

    fn restore(&self) -> ApplyResult<Lighting> {
        let device = self.session.device();
        restore_host_lighting(
            &self.active,
            &self.saved,
            &self.backups,
            |report| write_lighting_report(device, report),
            || read_lighting_on_device(device),
        )
    }

    pub fn finish(mut self) -> ApplyResult<byakko_protocol::nia87::lighting::Lighting> {
        // Drop must not repeat a failed or interrupted restoration.
        self.finished = true;
        self.restore()
    }
}

impl Drop for HostLightingSession {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.restore();
        }
    }
}

/// Stop is itself recovery. Rolling it back would re-enable a host effect
/// after its frame source has stopped. Restore the saved setting bytes once,
/// including onboard palette indices and fields hidden by the effect editor.
fn restore_host_lighting(
    active: &Lighting,
    saved: &Lighting,
    backup_dir: &std::path::Path,
    write: impl FnOnce(&[u8; 64]) -> Result<()>,
    read: impl FnOnce() -> Result<Lighting>,
) -> ApplyResult<Lighting> {
    let target = lighting_restore_report(saved);
    let backup = backup_lighting(backup_dir, active, &target).map_err(|error| ApplyFailure {
        message: format!(
            "Could not back up active lighting before restoration in {}. {error}",
            backup_dir.display()
        ),
        recovery: Recovery::Unverified,
    })?;
    let actual = write(&target)
        .and_then(|()| read())
        .map_err(|error| ApplyFailure {
            message: format!(
                "Host lighting restoration was not verified. {error}. Backup: {}",
                backup.path().display()
            ),
            recovery: Recovery::Unverified,
        })?;
    if &actual != saved {
        return Err(ApplyFailure {
            message: format!(
                "Host lighting readback differs from the saved baseline. Backup: {}",
                backup.path().display()
            ),
            recovery: Recovery::Failed,
        });
    }
    Ok(actual)
}

pub(super) fn read_lighting_on_device(
    device: &Handle,
) -> Result<byakko_protocol::nia87::lighting::Lighting> {
    let response = read_payload(
        device,
        byakko_protocol::nia87::lighting::LED_READ_COMMAND,
        0,
        0,
    )?;
    if response[0] != byakko_protocol::nia87::lighting::LED_READ_COMMAND {
        return Err("Lighting read returned an unrelated opcode".into());
    }
    Ok(byakko_protocol::nia87::lighting::Lighting::decode(
        &response,
    )?)
}

pub(super) fn write_lighting_report(device: &Handle, report: &[u8; 64]) -> Result<()> {
    let mut host = [0u8; 65];
    host[1..].copy_from_slice(report);
    device.send_setter(&host)?;
    std::thread::sleep(pacing::LIGHTING_SETTER);
    Ok(())
}

/// Submit ordinary global lighting with a durable raw backup. A successful
/// return means the transport accepted the setter, not that a getter verified
/// firmware persistence. Host start and restore use the verified path below.
pub fn apply_lighting(
    expected: &byakko_protocol::nia87::lighting::Lighting,
    setting: &byakko_protocol::nia87::lighting::LightingSetting,
    backup_dir: &std::path::Path,
) -> ApplyResult<byakko_protocol::nia87::lighting::Lighting> {
    apply_lighting_with(Selection::Unique, expected, setting, backup_dir)
}

pub(super) fn apply_lighting_with(
    selection: Selection<'_>,
    expected: &byakko_protocol::nia87::lighting::Lighting,
    setting: &byakko_protocol::nia87::lighting::LightingSetting,
    backup_dir: &std::path::Path,
) -> ApplyResult<byakko_protocol::nia87::lighting::Lighting> {
    let session = Session::open_for_write(selection)?;
    apply_lighting_on_device(
        session.device(),
        expected,
        setting,
        backup_dir,
        CompletionPolicy::TransportAccepted,
    )
}

fn backup_lighting(
    backup_dir: &std::path::Path,
    expected: &Lighting,
    target: &[u8; 64],
) -> Result<DurableBackup> {
    save_json_backup(
        backup_dir,
        "lighting-before",
        &serde_json::json!({
            "format_version": 1,
            "firmware": FirmwareProfile::SUPPORTED.firmware,
            "profile": FirmwareProfile::SUPPORTED.profile,
            "before": expected,
            "target_report": target.as_slice(),
        }),
    )
}

fn apply_lighting_on_device(
    device: &Handle,
    expected: &byakko_protocol::nia87::lighting::Lighting,
    setting: &byakko_protocol::nia87::lighting::LightingSetting,
    backup_dir: &std::path::Path,
    policy: CompletionPolicy,
) -> ApplyResult<byakko_protocol::nia87::lighting::Lighting> {
    if expected.raw()[0] != byakko_protocol::nia87::lighting::LED_READ_COMMAND
        || expected.recognized_setting().is_none()
    {
        return Err(not_attempted(
            "Lighting baseline is not a recognized Nia87 LED response",
        ));
    }
    let target = byakko_protocol::nia87::lighting::write_report(setting).map_err(not_attempted)?;
    if policy.can_use_cache(expected, &target) {
        return Ok(expected.clone());
    }

    let backup = backup_lighting(backup_dir, expected, &target).map_err(not_attempted)?;

    if matches!(policy, CompletionPolicy::TransportAccepted) {
        // The captured official UI updates its cache after the setter without
        // a getter. Keep transport acceptance distinct from verified reads.
        let submitted = submitted_lighting(expected, &target).map_err(not_attempted)?;
        submit_lighting_report(&target, backup.path(), |report| {
            write_lighting_report(device, report)
        })?;
        return Ok(submitted);
    }

    let restore_report = lighting_restore_report(expected);
    apply_roundtrip(
        &backup,
        VerifiedStep {
            write: || write_lighting_report(device, &target),
            matches: |actual: &byakko_protocol::nia87::lighting::Lighting| {
                lighting_matches_report(actual, &target, expected)
            },
            mismatch: "Lighting readback differs in setting or reserved response bytes",
        },
        VerifiedStep {
            write: || write_lighting_report(device, &restore_report),
            matches: |actual: &byakko_protocol::nia87::lighting::Lighting| {
                lighting_matches_report(actual, &restore_report, expected)
            },
            mismatch: "Lighting restoration could not be verified",
        },
        || read_lighting_on_device(device),
        lighting_apply_error,
    )
}

fn submit_lighting_report(
    report: &[u8; 64],
    backup: &std::path::Path,
    mut send: impl FnMut(&[u8; 64]) -> Result<()>,
) -> ApplyResult<()> {
    send(report).map_err(|error| {
        if no_logical_setter_sent(error.as_ref()) {
            return not_attempted(format!("{error}; backup {}", backup.display()));
        }
        ApplyFailure {
            message: format!(
                "Lighting upload stopped after a transport error: {error}. Device state is unknown; no automatic restore sent. Backup: {}",
                backup.display()
            ),
            recovery: Recovery::Unverified,
        }
    })
}

#[cfg(test)]
mod submission_tests {
    use super::*;

    fn response(fields: [u8; 7]) -> Lighting {
        let mut raw = [0; 64];
        raw[0] = 0x87;
        raw[1..8].copy_from_slice(&fields);
        raw[63] = 0xab;
        Lighting::decode(&raw).unwrap()
    }

    fn backup_directory() -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("byakko-host-{}-{stamp}", std::process::id()))
    }

    #[test]
    fn stopping_preserves_onboard_fields_and_backs_up_active_mode_before_sending() {
        let active = response([22, 4, 3, 4, 0, 255, 0]);
        for saved in [
            response([3, 2, 4, 0, 255, 255, 255]),   // Onboard Neon
            response([1, 4, 3, 5, 0, 0, 0]),         // Onboard palette index
            response([13, 4, 2, 0x20, 0, 200, 200]), // Picture layer 3
            response([1, 4, 4, 7, 250, 255, 250]),   // Official white
        ] {
            assert!(saved.recognized_setting().is_some());
            let dir = backup_directory();
            let restored = restore_host_lighting(
                &active,
                &saved,
                &dir,
                |sent| {
                    assert_eq!(sent[0], 7);
                    assert_eq!(&sent[1..8], &saved.raw()[1..8]);
                    assert_eq!(sent[..9].iter().copied().fold(0u8, u8::wrapping_add), 0xff);
                    assert_eq!(&sent[9..], &[0; 55]);
                    let file = std::fs::read_dir(&dir)?.next().unwrap()?.path();
                    let backup: serde_json::Value = serde_json::from_slice(&std::fs::read(file)?)?;
                    assert_eq!(backup["before"], serde_json::json!(active));
                    assert_eq!(backup["target_report"], serde_json::json!(sent.as_slice()));
                    Ok(())
                },
                || Ok(saved.clone()),
            )
            .unwrap();
            assert_eq!(restored, saved);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn stopping_never_resubmits_host_mode_after_failed_restoration() {
        let active = response([21, 4, 4, 7, 0, 0, 0]);
        let saved = response([3, 2, 4, 0, 255, 255, 255]);
        for (fault, expected) in [
            ("backup", Recovery::Unverified),
            ("write", Recovery::Unverified),
            ("read", Recovery::Unverified),
            ("active", Recovery::Failed),
            ("reserved", Recovery::Failed),
        ] {
            let dir = backup_directory();
            if fault == "backup" {
                std::fs::write(&dir, b"not a directory").unwrap();
            }
            let mut writes = Vec::new();
            let mut reads = 0;
            let error = restore_host_lighting(
                &active,
                &saved,
                &dir,
                |sent| {
                    writes.push(sent[1]);
                    if fault == "write" {
                        Err("disconnected".into())
                    } else {
                        Ok(())
                    }
                },
                || {
                    reads += 1;
                    match fault {
                        "read" => Err("timeout".into()),
                        "active" => Ok(active.clone()),
                        "reserved" => {
                            let mut raw = saved.raw().to_owned();
                            raw[63] ^= 1;
                            Ok(Lighting::decode(&raw)?)
                        }
                        _ => panic!("read after failed backup or write"),
                    }
                },
            )
            .unwrap_err();
            assert_eq!(error.recovery, expected);
            assert!(error.message.contains(&*dir.to_string_lossy()));
            assert_eq!(reads, usize::from(!matches!(fault, "backup" | "write")));
            if fault == "backup" {
                assert!(writes.is_empty());
                std::fs::remove_file(dir).unwrap();
            } else {
                assert_eq!(writes, [3]);
                std::fs::remove_dir_all(dir).unwrap();
            }
        }
    }

    #[test]
    fn matching_cached_parameters_cannot_complete_a_verified_host_operation() {
        let mut raw = [0; 64];
        raw[..8].copy_from_slice(&[0x87, 20, 4, 2, 0, 0, 255, 0]);
        let cached = byakko_protocol::nia87::lighting::Lighting::decode(&raw).unwrap();
        let report = lighting_restore_report(&cached);
        assert!(CompletionPolicy::TransportAccepted.can_use_cache(&cached, &report));
        assert!(!CompletionPolicy::VerifiedReadback.can_use_cache(&cached, &report));
    }

    #[test]
    fn only_receiver_frames_send_a_length_and_wait_before_each_payload() {
        let stream = std::cell::RefCell::new(Vec::new());
        let send = |payload: &[u8; 64]| {
            stream.borrow_mut().push(transport::host_report(*payload));
            Ok(())
        };
        for (i, frame) in [Frame::Screen([1, 2, 3]), Frame::Music([6; 32])]
            .into_iter()
            .enumerate()
        {
            let mut waited = false;
            HostLink::Receiver
                .send(frame, send, |delay| {
                    assert_eq!(delay, Duration::from_millis(10));
                    assert_eq!(stream.borrow().len(), i * 2 + 1);
                    waited = true;
                })
                .unwrap();
            assert!(waited);
        }
        HostLink::Wired
            .send(Frame::Music([6; 32]), send, |_| panic!("unexpected wait"))
            .unwrap();
        let sent = stream.into_inner();
        assert_eq!(sent.len(), 5);
        assert_eq!(&sent[0][..3], &[0, 0xfe, 8]);
        assert_eq!(&sent[1][..5], &[0, 0x0e, 1, 2, 3]);
        assert_eq!(&sent[2][..3], &[0, 0xfe, 16]);
        assert_eq!(&sent[3][..3], &[0, 0x0d, 0x66]);
        assert_eq!(&sent[4][9..41], &[6; 32]);
    }

    #[test]
    fn bluetooth_frames_are_single_stream_reports_without_receiver_controls() {
        let mut sent = Vec::new();
        for frame in [Frame::Screen([4, 5, 6]), Frame::Music([3; 32])] {
            HostLink::Bluetooth
                .send(
                    frame,
                    |payload| {
                        crate::nia87::bluetooth::send_frame(
                            payload,
                            |report| {
                                sent.push(*report);
                                Ok(())
                            },
                            |wait| {
                                std::thread::sleep(wait);
                                Ok(None)
                            },
                        )
                    },
                    |_| panic!("unexpected receiver delay"),
                )
                .unwrap();
        }
        assert_eq!(sent.len(), 2);
        assert_eq!(&sent[0][..7], &[6, 0x56, 0x0c, 0x0e, 4, 5, 6]);
        assert_eq!(&sent[1][..5], &[6, 0x56, 0x0c, 0x0d, 0x33]);
    }

    #[test]
    fn failed_length_stops_before_wait_or_frame() {
        let reject = |report: &[u8; 64]| {
            assert_eq!(report[0], 0xfe);
            Err("length rejected".into())
        };
        assert!(
            HostLink::Receiver
                .send(Frame::Screen([0; 3]), reject, |_| panic!("unexpected wait"))
                .is_err()
        );
    }

    #[test]
    fn ordinary_submission_sends_once_without_read_or_restore() {
        let report = [7; 64];
        let backup = std::path::Path::new("lighting-before.json");
        let mut sends = 0;
        submit_lighting_report(&report, backup, |sent| {
            sends += 1;
            assert_eq!(sent, &report);
            Ok(())
        })
        .unwrap();
        assert_eq!(sends, 1);

        let failure = submit_lighting_report(&report, backup, |_| {
            sends += 1;
            Err("Disconnected".into())
        })
        .unwrap_err();
        assert_eq!(sends, 2);
        assert_eq!(failure.recovery, Recovery::Unverified);
        assert!(failure.message.contains("Disconnected"));
        assert!(failure.message.contains("no automatic restore"));
    }

    #[test]
    fn submitted_revision_changes_only_known_setting_bytes() {
        let mut original = [0xa5; 64];
        original[..8].copy_from_slice(&[0x87, 1, 4, 4, 7, 1, 2, 3]);
        let expected = byakko_protocol::nia87::lighting::Lighting::decode(&original).unwrap();
        let mut report = [0; 64];
        report[..8].copy_from_slice(&[0x07, 2, 3, 2, 8, 9, 8, 7]);
        let submitted = submitted_lighting(&expected, &report).unwrap();
        assert_eq!(submitted.raw()[0], 0x87);
        assert_eq!(&submitted.raw()[1..8], &report[1..8]);
        assert_eq!(&submitted.raw()[8..], &original[8..]);
    }
}
