//! Explicit allowlist for local exports. Device paths and free-form errors can
//! identify a machine, so project typed outcomes instead of logging messages.
use super::{connection::Connection, discovery::Availability};
use byakko_core::{
    contract::{Problem, Recovery},
    editor::Status,
    library::archive::CaptureStatus,
    model::{lighting, settings},
    session::Session,
};
use byakko_devices::HostStats;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize)]
pub enum RunOutcome {
    Preparing,
    SourceFailed,
    Cancelled,
    StartRejected,
    WorkerDisconnected,
    Started,
    Restored,
    Failed { recovery: Recovery },
}

#[derive(Serialize)]
pub struct Run {
    transport: Option<&'static str>,
    mode: String,
    source: lighting::HostSource,
    requested_setting: Option<lighting::Setting>,
    before_start: Value,
    pub outcome: RunOutcome,
    pub worker: Option<HostStats>,
}

impl Run {
    pub fn new(
        session: &Session,
        transport: Option<&'static str>,
        mode: &lighting::HostMode,
        setting: Option<lighting::Setting>,
    ) -> Self {
        Self {
            transport,
            mode: mode.id.clone(),
            source: mode.source,
            requested_setting: setting,
            before_start: cached_lighting(session),
            outcome: RunOutcome::Preparing,
            worker: None,
        }
    }
}

fn status<S>(status: &Status<S>) -> &'static str {
    match status {
        Status::Unloaded => "unloaded",
        Status::Ready => "ready",
        Status::Conflict { .. } => "conflict",
        Status::Unverified { problem } => match problem {
            Problem::ReadRequired => "read_required",
            Problem::Read(_) => "read_failed",
            Problem::Apply(_) => "apply_failed",
            Problem::InvalidApplyResult(_) => "invalid_apply_result",
            Problem::ApplyReadbackMismatch => "readback_mismatch",
        },
    }
}

fn cached_lighting(session: &Session) -> Value {
    let lighting = session.lighting();
    let baseline = lighting.and_then(|editor| editor.baseline());
    let content = baseline.map(|snapshot| match &snapshot.content {
        lighting::Content::Editable(setting) => json!({"setting": setting}),
        lighting::Content::HostActive { mode_id } => json!({"host_mode": mode_id}),
        lighting::Content::Opaque { .. } => json!({"opaque": true}),
    });
    let settings = session.settings();
    let backlight = settings.and_then(|editor| {
        let settings::Content::Editable(values) = &editor.baseline()?.content else {
            return None;
        };
        match values.get("backlight")? {
            settings::Value::Toggle(enabled) => Some(*enabled),
            _ => None,
        }
    });
    json!({
        "lighting_status": lighting.map(|editor| status(editor.status())),
        "lighting_evidence": baseline.map(|snapshot| &snapshot.evidence),
        "lighting_baseline": content,
        "settings_status": settings.map(|editor| status(editor.status())),
        "backlight_enabled": backlight,
    })
}

pub fn report(
    session: &Session,
    link: &Connection,
    last_run: Option<&Run>,
) -> Result<Vec<u8>, String> {
    let discovery = match link.presence() {
        Availability::Unknown => "unknown",
        Availability::Missing => "missing",
        Availability::BluetoothKeyboard => "bluetooth_keyboard",
        Availability::BluetoothNia87 => "bluetooth_nia87",
        Availability::Ready(_) => "ready",
        Availability::Choices(_) => "choices",
        Availability::Ambiguous { .. } => "ambiguous",
        Availability::Error(_) => "error",
    };
    let capture = session.archive().map(|archive| match archive.status() {
        CaptureStatus::Empty => "empty",
        CaptureStatus::Ready => "ready",
        CaptureStatus::Failed(_) => "failed",
    });
    let report = json!({
        "format": "byakko-session-report",
        "version": 1,
        "app_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "backend": session.descriptor().backend_id,
        "current": {
            "selected_transport": link.selected_label(),
            "connected": matches!(session.connection(), byakko_core::session::Connection::Connected { .. }),
            "last_discovery": discovery,
            "manual_read_required": session.requires_manual_read(),
            "keymap_status": status(session.keymap().status()),
            "firmware_summary": byakko_devices::nia87::firmware_summary(session),
            "cached_lighting": cached_lighting(session),
            "configuration_capture": capture,
        },
        "last_follow_attempt": last_run,
    });
    serde_json::to_vec_pretty(&report).map_err(|error| error.to_string())
}
