//! Browser presentation boundary for the shared core session. The JSON protocol
//! carries core-owned commands and completions without interpreting device bytes.
use byakko_core::{
    contract::{Command, Completion, DeviceChange},
    editor::{Editor, Feature, Status, keymap_presets::TypingPreset},
    library::archive::CaptureStatus,
    model::macros,
    session::{Connection, Outcome, Session},
    workflow::{
        host::HostOutcome,
        observation::{self, Observation},
    },
};
use byakko_protocol::nia87::{
    adapter, archive_adapter, lighting_adapter, macro_adapter, notifications, picture_adapter,
    settings_adapter,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct BrowserSession {
    session: Session,
    observation: Observation,
}

#[wasm_bindgen]
impl BrowserSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Result<BrowserSession, JsValue> {
        let session = Session::new(adapter::descriptor())
            .and_then(|session| session.with_lighting(lighting_adapter::capabilities()))
            .and_then(|session| session.with_picture(picture_adapter::capabilities()))
            .and_then(|session| session.with_macros(macro_adapter::capabilities()))
            .and_then(|session| session.with_settings(settings_adapter::capabilities()))
            .and_then(|session| session.with_archive(archive_adapter::capabilities()))
            .map_err(|error| JsValue::from_str(&error))?;
        Ok(Self {
            session,
            observation: Observation::default(),
        })
    }

    /// Intent JSON uses {type, feature?, change?, slot?, layer?, key?, binding?}.
    /// Changes use the corresponding byakko-core serde enum representation.
    /// Every response contains the current view, even when an intent is rejected.
    pub fn dispatch(&mut self, input: &str) -> String {
        let result = serde_json::from_str::<Value>(input)
            .map_err(|error| error.to_string())
            .and_then(|intent| self.dispatch_value(&intent));
        self.response(result)
    }

    /// Completion JSON is byakko_core::contract::Completion. Correlation and
    /// continuation workflows are checked by Session::accept.
    pub fn accept(&mut self, input: &str) -> String {
        let result = serde_json::from_str::<Completion>(input)
            .map_err(|error| error.to_string())
            .map(|completion| {
                let accepted = self.session.accept(completion);
                if matches!(accepted, Outcome::FactoryReset(Ok(()))) {
                    self.observation.after_factory_reset(&self.session);
                }
                outcome(accepted)
            });
        self.response(result)
    }

    pub fn view(&self) -> String {
        self.view_value().to_string()
    }
}

struct ResultValue {
    command: Option<Command>,
    outcome: Option<Value>,
}

impl ResultValue {
    fn command(command: Command) -> Self {
        Self {
            command: Some(command),
            outcome: None,
        }
    }

    fn done() -> Self {
        Self {
            command: None,
            outcome: None,
        }
    }

    fn note(value: Value) -> Self {
        Self {
            command: None,
            outcome: Some(value),
        }
    }
}

impl BrowserSession {
    fn dispatch_value(&mut self, intent: &Value) -> Result<ResultValue, String> {
        let kind = required_str(intent, "type")?;
        let feature = || required_str(intent, "feature");
        let command = match kind {
            "connect" => {
                let generation = self.session.connect()?;
                self.observation = Observation::default();
                return Ok(ResultValue::note(
                    json!({"kind": "connected", "generation": generation}),
                ));
            }
            "disconnect" => {
                self.session.disconnect()?;
                self.observation = Observation::default();
                return Ok(ResultValue::note(json!({"kind": "disconnected"})));
            }
            "refreshNext" => {
                return Ok(ResultValue {
                    command: self.session.refresh_next()?,
                    outcome: None,
                });
            }
            "notification" => {
                let generation = required_u64(intent, "generation")?;
                if self.session.connection() != &(Connection::Connected { generation }) {
                    return Ok(ResultValue::note(json!({"kind": "ignored"})));
                }
                let report_id: u8 = parse_field(intent, "reportId")?;
                let payload: Vec<u8> = parse_field(intent, "payload")?;
                if let Some(change) = notifications::decode(report_id, &payload) {
                    if change == DeviceChange::Configuration {
                        self.session.configuration_changed();
                    }
                    self.observation
                        .receive(change, required_u64(intent, "nowMs")?, &self.session);
                    return Ok(ResultValue::note(
                        json!({"kind": "deviceChanged", "cancelCatalog": change == DeviceChange::Configuration}),
                    ));
                }
                return Ok(ResultValue::done());
            }
            "observeNext" => {
                let now_ms = required_u64(intent, "nowMs")?;
                return Ok(ResultValue {
                    command: if self.observation.queued()
                        && observation::can_observe(&self.session)
                        && self.observation.ready(now_ms)
                    {
                        self.observation.next(&mut self.session)?
                    } else {
                        None
                    },
                    outcome: None,
                });
            }
            "cancelCatalog" => {
                self.session.cancel_catalog();
                return Ok(ResultValue::note(
                    json!({"kind": "catalogCancelled", "cancelCatalog": true}),
                ));
            }
            "hostStart" => {
                let start = self.session.start_host(
                    required_str(intent, "mode")?,
                    intent
                        .get("setting")
                        .filter(|value| !value.is_null())
                        .cloned()
                        .map(parse)
                        .transpose()?,
                )?;
                return Ok(ResultValue::note(
                    json!({"kind": "hostStart", "start": start}),
                ));
            }
            "hostUpdate" => {
                let update = self.session.update_host(parse_field(intent, "setting")?)?;
                return Ok(ResultValue::note(
                    json!({"kind": "hostUpdate", "update": update}),
                ));
            }
            "hostStop" => {
                return Ok(ResultValue::note(
                    json!({"kind": "hostStop", "ticket": self.session.stop_host()}),
                ));
            }
            "hostEvent" => {
                let result = self.session.accept_host(parse_field(intent, "event")?);
                let (kind, detail) = match result {
                    HostOutcome::Ignored => ("ignored", Value::Null),
                    HostOutcome::Started => ("hostStarted", Value::Null),
                    HostOutcome::Stopping => ("hostStopping", Value::Null),
                    HostOutcome::Finished => ("hostFinished", Value::Null),
                    HostOutcome::Failed(failure) => ("hostFailed", json!(failure)),
                };
                return Ok(ResultValue::note(json!({"kind": kind, "detail": detail})));
            }
            "read" => match feature()? {
                "keymap" => self.session.read()?,
                "lighting" => self.session.read_lighting()?,
                "picture" => self.session.read_picture()?,
                "macro" => self.session.read_macro()?,
                "settings" => self.session.read_settings()?,
                _ => return Err("Unknown feature".into()),
            },
            "edit" => {
                let change = intent.get("change").ok_or("Missing change")?.clone();
                match feature()? {
                    "keymap" => self.session.edit(parse(change)?)?,
                    "lighting" => self.session.edit_lighting(parse(change)?)?,
                    "picture" => self.session.edit_picture(parse(change)?)?,
                    "macro" => self.session.edit_macro(parse(change)?)?,
                    "settings" => self.session.edit_settings(parse(change)?)?,
                    _ => return Err("Unknown feature".into()),
                }
                return Ok(ResultValue::done());
            }
            "revert" => {
                match feature()? {
                    "keymap" => self.session.revert()?,
                    "lighting" => self.session.revert_lighting()?,
                    "picture" => self.session.revert_picture()?,
                    "macro" => self.session.revert_macro()?,
                    "settings" => self.session.revert_settings()?,
                    _ => return Err("Unknown feature".into()),
                }
                return Ok(ResultValue::done());
            }
            "apply" => match feature()? {
                "keymap" => self.session.save()?,
                "lighting" => self.session.save_lighting()?,
                "picture" => self.session.save_picture()?,
                "macro" => self.session.save_macro()?,
                "settings" => self.session.save_settings()?,
                _ => return Err("Unknown feature".into()),
            },
            "stagePicture" => {
                self.session
                    .stage_picture_snapshot(&parse_field(intent, "snapshot")?)?;
                return Ok(ResultValue::done());
            }
            "stageFnDefaults" => {
                adapter::stage_fn_defaults(&mut self.session)?;
                return Ok(ResultValue::done());
            }
            "stageKeyDefault" => {
                let change = adapter::key_default(
                    &self.session,
                    required_str(intent, "layer")?,
                    required_str(intent, "key")?,
                )
                .ok_or("Choose an editable key with a known default")?;
                self.session.edit(change)?;
                return Ok(ResultValue::done());
            }
            "exportKeyPreset" => {
                let document = self.session.key_preset()?;
                return Ok(ResultValue::note(
                    json!({"kind":"keyPresetExported","document":document}),
                ));
            }
            "stageKeyPreset" => {
                self.session
                    .stage_key_preset(parse_field(intent, "document")?)?;
                return Ok(ResultValue::done());
            }
            "stageTypingPreset" => {
                let preset = match required_str(intent, "preset")? {
                    "Colemak" => TypingPreset::Colemak,
                    "Dvorak" => TypingPreset::Dvorak,
                    _ => return Err("Unknown typing preset".into()),
                };
                self.session
                    .stage_typing_preset(required_str(intent, "layer")?, preset)?;
                return Ok(ResultValue::done());
            }
            "selectMacro" => {
                self.session.select_macro(required_str(intent, "slot")?)?;
                return Ok(ResultValue::done());
            }
            "initializeMacro" => {
                let editor = self.session.macros().ok_or("Macros are not supported")?;
                let draft = editor.draft().ok_or("Read this macro slot first")?;
                if editor.status() != &Status::Ready || editor.dirty() || !draft.events.is_empty() {
                    return Err("Only a clean, empty macro can be initialized".into());
                }
                let count = draft.repeat_count;
                let range = &editor.capabilities().editable_repeat_counts;
                if !range.contains(&count) {
                    self.session
                        .edit_macro(macros::Edit::Repeat(*range.start()))?;
                }
                return Ok(ResultValue::done());
            }
            "discoverMacros" => self.session.request_macro_catalog()?,
            "factoryReset" => {
                let generation = required_u64(intent, "generation")?;
                if self.session.connection() != &(Connection::Connected { generation }) {
                    return Err("Connection changed. Review the keyboard before resetting.".into());
                }
                self.session.factory_reset()?
            }
            "captureArchive" => self.session.capture_archive()?,
            "exportArchive" => {
                if self.session.busy() || self.session.recording() || !self.session.host().is_idle()
                {
                    return Err("Wait for the current activity before exporting".into());
                }
                let capture = self
                    .session
                    .archive()
                    .ok_or("Archive capture is not supported")?;
                let archive = capture
                    .captured()
                    .ok_or("Capture a diagnostic archive before exporting")?;
                archive_adapter::validate_export(archive)?;
                let document = std::str::from_utf8(&archive.bytes)
                    .map_err(|error| format!("Captured archive is not UTF-8: {error}"))?;
                return Ok(ResultValue::note(
                    json!({"kind": "archiveExported", "document": document}),
                ));
            }
            "macroCandidate" => {
                return Ok(ResultValue::note(
                    json!({"kind": "macroCandidate", "slot": self.session.macro_candidate()?}),
                ));
            }
            "saveAndAssignMacro" => self.session.save_and_assign_macro(
                required_str(intent, "layer")?,
                required_str(intent, "key")?,
                required_str(intent, "binding")?,
            )?,
            "preparePicture" => {
                let command = self.session.prepare_picture()?;
                return Ok(ResultValue {
                    outcome: command
                        .is_none()
                        .then(|| json!({"kind": "picturePrepared"})),
                    command,
                });
            }
            "importMacroDocument" => {
                let document = parse_field(intent, "document")?;
                let metadata = self.session.stage_macro_document(&document)?;
                return Ok(ResultValue::note(json!({
                    "kind": "macroDocumentImported",
                    "name": metadata.name,
                    "binding": metadata.binding,
                })));
            }
            "exportMacroDocument" => {
                let document = self.session.export_macro_document(
                    required_str(intent, "name")?.to_owned(),
                    intent
                        .get("binding")
                        .map(|value| parse(value.clone()))
                        .transpose()?
                        .flatten(),
                )?;
                return Ok(ResultValue::note(
                    json!({"kind": "macroDocumentExported", "document": document}),
                ));
            }
            "recordStart" => {
                self.session
                    .start_recording(parse_field(intent, "policy")?)?;
                return Ok(ResultValue::done());
            }
            "recordInput" => {
                let action = parse_field(intent, "action")?;
                let at = required_u64(intent, "nowMs")?;
                let transition = self.session.record_input(action, at)?;
                return Ok(ResultValue::note(
                    json!({"kind": format!("{transition:?}")}),
                ));
            }
            "recordStop" => {
                let result = self
                    .session
                    .stop_recording(required_u64(intent, "nowMs")?)?;
                return Ok(ResultValue::note(json!({"kind": format!("{result:?}")})));
            }
            _ => return Err("Unknown intent type".into()),
        };
        Ok(ResultValue::command(command))
    }

    fn response(&self, result: Result<ResultValue, String>) -> String {
        match result {
            Ok(result) => json!({
                "ok": true,
                "command": result.command,
                "outcome": result.outcome,
                "view": self.view_value(),
            })
            .to_string(),
            Err(error) => json!({
                "ok": false,
                "error": error,
                "command": null,
                "view": self.view_value(),
            })
            .to_string(),
        }
    }

    fn view_value(&self) -> Value {
        let session = &self.session;
        let connection = match session.connection() {
            Connection::Disconnected => json!({"kind": "disconnected"}),
            Connection::Connected { generation } => {
                json!({"kind": "connected", "generation": generation})
            }
        };
        let idle = !session.busy() && !session.recording() && session.host().is_idle();
        let can_read = matches!(session.connection(), Connection::Connected { .. }) && idle;
        let can_edit =
            !session.blocks_editing() && !session.recording() && session.host().is_idle();
        let macros = session.macros().map(|editor| {
            let library = session.macro_library().expect("macro editor owns library");
            let occupancy = library
                .slots()
                .iter()
                .map(|(slot, value)| (slot.clone(), json!(format!("{value:?}"))))
                .collect::<serde_json::Map<_, _>>();
            json!({
                "editor": feature_value(editor, can_read, can_edit, idle),
                "capabilities": editor.capabilities(),
                "slot": editor.slot(),
                "occupancy": occupancy,
                "discoveryBusy": library.scanning(),
                "discoveryError": library.error(),
            })
        });
        json!({
            "connection": connection,
            "appVersion": env!("CARGO_PKG_VERSION"),
            "firmwareSummary": adapter::firmware_summary(session),
            "busy": session.busy(),
            "blocksEditing": session.blocks_editing(),
            "recording": session.recording(),
            "host": {"phase": format!("{:?}", session.host().phase()), "mode": session.host().mode_id(), "ticket": session.host().ticket()},
            "requiresManualRead": session.requires_manual_read(),
            "observation": {
                "queued": self.observation.queued(),
                "dueMs": self.observation.due_ms(),
                "canRead": observation::can_observe(session),
            },
            "descriptor": session.descriptor(),
            "keyDefaults": adapter::key_defaults(session),
            "keymap": feature_value(session.keymap(), can_read, can_edit, idle),
            "lighting": session.lighting().map(|editor| json!({
                "editor": lighting_value(editor, can_read, can_edit, idle),
                "capabilities": editor.capabilities()
            })),
            "picture": session.picture().map(|editor| json!({
                "editor": feature_value(editor, can_read, can_edit, idle),
                "capabilities": editor.capabilities()
            })),
            "macros": macros,
            "settings": session.settings().map(|editor| json!({
                "editor": feature_value(editor, can_read, can_edit, idle),
                "capabilities": editor.capabilities(),
            })),
            "archive": session.archive().map(|capture| {
                let status = match capture.status() {
                    CaptureStatus::Empty => json!({"kind": "empty"}),
                    CaptureStatus::Ready => json!({"kind": "ready"}),
                    CaptureStatus::Failed(problem) => json!({"kind": "failed", "problem": format!("{problem:?}")}),
                };
                json!({
                    "capabilities": capture.capabilities(),
                    "formatId": capture.captured().map_or(&capture.capabilities().format_id, |archive| &archive.format_id),
                    "status": status,
                    "capturedBytes": capture.captured().map(|archive| archive.bytes.len()),
                    "canCapture": can_read,
                    "canFactoryReset": session.check_factory_reset().is_ok(),
                    "canExport": idle && capture.captured().is_some(),
                })
            }),
        })
    }
}

fn feature_value<F: Feature>(
    editor: &Editor<F>,
    can_read: bool,
    can_edit: bool,
    idle: bool,
) -> Value
where
    F::Snapshot: Serialize,
    F::Value: Serialize,
{
    let ready = editor.status() == &Status::Ready;
    let has_draft = editor.draft().is_some();
    let applying = editor.submitted().is_some();
    json!({
        "baseline": editor.baseline(),
        "draft": editor.draft(),
        "submitted": editor.submitted(),
        "status": editor.status(),
        "dirty": editor.dirty(),
        "canRead": can_read,
        "canEdit": ready && has_draft && can_edit,
        "canApply": ready && editor.dirty() && can_read && !applying,
        "canRevert": editor.baseline().is_some() && !applying && idle,
    })
}

fn lighting_value(
    editor: &Editor<byakko_core::editor::lighting::LightingRules>,
    can_read: bool,
    can_edit: bool,
    idle: bool,
) -> Value {
    use byakko_core::model::lighting::Content;

    let can_select_effect = editor.status() == &Status::Ready
        && can_edit
        && (editor.draft().is_some()
            || matches!(
                editor.baseline().map(|snapshot| &snapshot.content),
                Some(Content::HostActive { .. })
            ));
    let mut value = feature_value(editor, can_read, can_edit, idle);
    value["canSelectEffect"] = json!(can_select_effect);
    value
}

fn required_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing or invalid {key}"))
}

fn required_u64(value: &Value, key: &str) -> Result<u64, String> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("Missing or invalid {key}"))
}

fn parse<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| error.to_string())
}

fn parse_field<T: DeserializeOwned>(value: &Value, key: &str) -> Result<T, String> {
    parse(
        value
            .get(key)
            .ok_or_else(|| format!("Missing {key}"))?
            .clone(),
    )
}

fn outcome(outcome: Outcome) -> ResultValue {
    let (kind, command, detail) = match outcome {
        Outcome::Ignored => ("ignored", None, Value::Null),
        Outcome::Loaded => ("loaded", None, Value::Null),
        Outcome::Saved => ("saved", None, Value::Null),
        Outcome::Conflict => ("conflict", None, Value::Null),
        Outcome::Failed(problem) => ("failed", None, json!(problem)),
        Outcome::MacroLoaded => ("macroLoaded", None, Value::Null),
        Outcome::MacroSaved => ("macroSaved", None, Value::Null),
        Outcome::LightingLoaded => ("lightingLoaded", None, Value::Null),
        Outcome::LightingSaved => ("lightingSaved", None, Value::Null),
        Outcome::PictureLoaded => ("pictureLoaded", None, Value::Null),
        Outcome::PictureSaved => ("pictureSaved", None, Value::Null),
        Outcome::SettingsLoaded => ("settingsLoaded", None, Value::Null),
        Outcome::SettingsSaved => ("settingsSaved", None, Value::Null),
        Outcome::FactoryReset(Ok(())) => ("factoryResetSent", None, Value::Null),
        Outcome::FactoryReset(Err(failure)) => ("factoryResetFailed", None, json!(failure)),
        Outcome::ArchiveCaptured => ("archiveCaptured", None, Value::Null),
        Outcome::ArchiveCaptureFailed(problem) => {
            ("archiveCaptureFailed", None, json!(format!("{problem:?}")))
        }
        Outcome::PicturePreparationFailed {
            lighting_applied,
            problem,
        } => (
            "picturePreparationFailed",
            None,
            json!({"lightingApplied": lighting_applied, "problem": match problem {
                byakko_core::workflow::Problem::Validation(reason) => json!({"Validation": reason}),
                byakko_core::workflow::Problem::Device(problem) => json!({"Device": problem}),
            }}),
        ),
        Outcome::CatalogLoaded => ("catalogLoaded", None, Value::Null),
        Outcome::CatalogFailed(problem) => ("catalogFailed", None, json!(problem)),
        Outcome::Continue(command) => ("continue", Some(command), Value::Null),
        Outcome::AssignmentSucceeded { macro_saved } => (
            "assignmentSucceeded",
            None,
            json!({"macroSaved": macro_saved}),
        ),
        Outcome::AssignmentFailed {
            macro_saved,
            problem,
        } => (
            "assignmentFailed",
            None,
            json!({"macroSaved": macro_saved, "problem": match problem {
                byakko_core::workflow::Problem::Validation(reason) => json!({"Validation": reason}),
                byakko_core::workflow::Problem::Device(problem) => json!({"Device": problem}),
            }}),
        ),
    };
    ResultValue {
        command,
        outcome: Some(json!({"kind": kind, "detail": detail})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use byakko_core::{
        contract::ApplyFailure,
        model::keymap::{self, Action, State},
    };
    use std::collections::BTreeMap;

    fn archive_fixture() -> byakko_core::model::archive::NativeArchive {
        use byakko_protocol::nia87::{
            configuration::Configuration, lighting::Lighting, settings::Settings,
        };
        let mut lighting = [0; 64];
        lighting[0] = 0x87;
        let mut replies = [[0; 64]; 4];
        for (reply, opcode) in replies.iter_mut().zip([0x91, 0x97, 0x92, 0x86]) {
            reply[0] = opcode;
        }
        let config = Configuration {
            keymaps: adapter::Snapshot {
                format_version: 1,
                firmware: 0x0100,
                profile: 0,
                base: vec![[0; 4]; 128],
                function: vec![[0; 4]; 128],
            },
            macros: vec![vec![0; 256]; 50],
            lighting: Lighting::decode(&lighting).unwrap(),
            picture: vec![[0; 3]; 128],
            settings: Settings::decode(&replies[0], &replies[1], &replies[2], &replies[3]).unwrap(),
        };
        archive_adapter::encode(&config).unwrap()
    }

    fn send(browser: &mut BrowserSession, intent: Value) -> Value {
        serde_json::from_str(&browser.dispatch(&intent.to_string())).unwrap()
    }

    fn load_keymap(browser: &mut BrowserSession) -> Value {
        let connected = send(browser, json!({"type": "connect"}));
        assert_eq!(connected["ok"], true);
        let read = send(browser, json!({"type": "read", "feature": "keymap"}));
        let command = &read["command"];
        let descriptor = browser.session.descriptor();
        let bindings = descriptor
            .layers
            .iter()
            .map(|layer| {
                (
                    layer.id.clone(),
                    descriptor
                        .keys
                        .iter()
                        .map(|key| (key.id.clone(), Action::Key(4)))
                        .collect(),
                )
            })
            .collect::<BTreeMap<_, BTreeMap<_, _>>>();
        let state = State {
            revision: vec![9],
            bindings,
        };
        let completion = json!({
            "generation": command["generation"],
            "operation": command["operation"],
            "payload": {"Keymap": {"Read": {"Ok": state}}}
        });
        serde_json::from_str(&browser.accept(&completion.to_string())).unwrap()
    }

    #[test]
    fn reset_requires_the_current_unedited_keyboard_and_correlated_result() {
        let mut browser = BrowserSession::new().unwrap();
        let loaded = load_keymap(&mut browser);
        let generation = loaded["view"]["connection"]["generation"].as_u64().unwrap();
        let reset = |generation| json!({"type":"factoryReset", "generation":generation});
        assert_eq!(send(&mut browser, reset(generation + 1))["ok"], false);
        let edit = send(
            &mut browser,
            json!({"type":"stageKeyDefault","layer":"base","key":"slot-004"}),
        );
        assert_eq!(edit["view"]["keymap"]["dirty"], true);
        let before = browser.view();
        assert_eq!(send(&mut browser, reset(generation))["ok"], false);
        assert_eq!(browser.view(), before);
        send(&mut browser, json!({"type":"revert","feature":"keymap"}));

        let command = send(&mut browser, reset(generation))["command"].clone();
        assert_eq!(command["payload"], "FactoryReset");
        let mut backup = archive_fixture();
        let mut document: Value = serde_json::from_slice(&backup.bytes).unwrap();
        document["version"] = json!(2);
        document["lighting_layers"] = json!([
            vec![[1u8; 3]; 128],
            vec![[2u8; 3]; 128],
            vec![[3u8; 3]; 128]
        ]);
        backup.format_id = byakko_protocol::nia87::configuration::RESET_FORMAT_ID.to_owned();
        backup.bytes = serde_json::to_vec(&document).unwrap();
        let mut reply = json!({"generation": generation + 1, "operation":command["operation"],
            "payload":{"FactoryReset":{"Ok":backup}}});
        let pending = browser.view();
        browser.accept(&reply.to_string());
        assert_eq!(browser.view(), pending);
        reply["generation"] = json!(generation);
        let accepted: Value = serde_json::from_str(&browser.accept(&reply.to_string())).unwrap();
        assert_eq!(accepted["outcome"]["kind"], "factoryResetSent");
        assert_eq!(accepted["view"]["archive"]["canExport"], true);
        assert_eq!(accepted["view"]["archive"]["formatId"], backup.format_id);
        let export = send(&mut browser, json!({"type":"exportArchive"}));
        assert_eq!(
            export["outcome"]["document"].as_str().unwrap().as_bytes(),
            backup.bytes
        );
        assert_eq!(accepted["view"]["keymap"]["canEdit"], false);
        assert_eq!(accepted["view"]["observation"]["queued"], true);
        let refreshed = send(&mut browser, json!({"type":"observeNext","nowMs":0}));
        assert!(refreshed["command"]["payload"]["Keymap"].is_object());
        let reading = browser.view();
        browser.accept(&reply.to_string());
        assert_eq!(browser.view(), reading);
    }

    #[test]
    fn reset_failures_invalidate_only_the_affected_features() {
        for (recovery, retained) in [
            ("NotAttempted", true),
            ("Verified", true),
            ("Failed", true),
            ("Unverified", false),
        ] {
            let mut browser = BrowserSession::new().unwrap();
            let loaded = load_keymap(&mut browser);
            let generation = &loaded["view"]["connection"]["generation"];
            let command = send(
                &mut browser,
                json!({"type":"factoryReset","generation":generation}),
            )["command"]
                .clone();
            let reply = json!({"generation":generation, "operation":command["operation"],
                "payload":{"FactoryReset":{"Err":{"message":"interrupted","recovery":recovery}}}});
            let result: Value = serde_json::from_str(&browser.accept(&reply.to_string())).unwrap();
            assert_eq!(result["outcome"]["kind"], "factoryResetFailed");
            assert_eq!(result["view"]["keymap"]["canEdit"], retained);
            assert_eq!(
                result["view"]["archive"]["canFactoryReset"],
                retained && recovery != "Failed"
            );
            assert_eq!(result["view"]["observation"]["queued"], false);
            assert!(result["command"].is_null());
        }
    }

    #[test]
    fn invalid_intent_keeps_shared_session_state() {
        let mut browser = BrowserSession::new().unwrap();
        let before = browser.view();
        let rejected: Value = serde_json::from_str(
            &browser.dispatch(r#"{"type":"edit","feature":"keymap","change":{}}"#),
        )
        .unwrap();
        assert_eq!(rejected["ok"], false);
        assert_eq!(browser.view(), before);
    }

    #[test]
    fn stale_completion_is_ignored_by_core() {
        let mut browser = BrowserSession::new().unwrap();
        let connected: Value =
            serde_json::from_str(&browser.dispatch(r#"{"type":"connect"}"#)).unwrap();
        let generation = connected["outcome"]["generation"].as_u64().unwrap();
        let completion = json!({
            "generation": generation,
            "operation": 999,
            "payload": {"Keymap": {"Read": {"Err": "stale"}}}
        });
        let result: Value = serde_json::from_str(&browser.accept(&completion.to_string())).unwrap();
        assert_eq!(result["outcome"]["kind"], "ignored");
    }

    #[test]
    fn preset_import_is_atomic_and_cannot_program_reserved_or_opaque_bindings() {
        let mut browser = BrowserSession::new().unwrap();
        load_keymap(&mut browser);
        let result = send(&mut browser, json!({"type":"exportKeyPreset"}));
        let mut preset = result["outcome"]["document"].clone();
        assert_eq!(preset["format"], "byakko-key-preset-v1");
        assert!(preset.get("revision").is_none());
        let edits = preset["assignments"].as_array_mut().unwrap();
        edits[0]["action"] = json!({"Key":5});
        let before = browser.view();
        for invalid in [
            json!({"layer":"base","key":"slot-059","action":{"Key":6}}),
            json!({"layer":"fn","key":"slot-009","action":{"Opaque":{"backend_id":"nia87","data":[0,0,6,0],"label":"B"}}}),
            json!({"layer":"base","key":"slot-009","action":{"Macro":{"slot":1,"mode":1}}}),
        ] {
            let mut document = preset.clone();
            document["assignments"] = json!([preset["assignments"][0], invalid]);
            assert_eq!(
                send(
                    &mut browser,
                    json!({"type":"stageKeyPreset","document":document})
                )["ok"],
                false
            );
            assert_eq!(browser.view(), before);
        }
        let stage = json!({"type":"stageKeyPreset","document":preset});
        let result = send(&mut browser, stage.clone());
        assert_eq!(result["ok"], true);
        assert!(result["command"].is_null());
        assert_eq!(result["view"]["keymap"]["dirty"], true);
        let staged = browser.view();
        assert_eq!(send(&mut browser, stage)["ok"], false);
        assert_eq!(browser.view(), staged);
    }

    #[test]
    fn key_default_uses_the_selected_position_and_rejects_reserved_keys() {
        let mut browser = BrowserSession::new().unwrap();
        load_keymap(&mut browser);
        let reset = |layer, key| json!({"type":"stageKeyDefault", "layer":layer, "key":key});
        let result = send(&mut browser, reset("base", "slot-004"));
        assert_eq!(result["ok"], true);
        assert!(result["command"].is_null());
        assert_eq!(
            result["view"]["keymap"]["draft"]["base"]["slot-004"]["Key"],
            225
        );
        let before = browser.view();
        for (layer, key) in [
            ("base", "slot-059"),
            ("fn", "slot-009"),
            ("base", "slot-010"),
        ] {
            assert_eq!(send(&mut browser, reset(layer, key))["ok"], false);
            assert_eq!(browser.view(), before);
        }
    }

    #[test]
    fn protected_position_rejection_retains_draft() {
        let mut browser = BrowserSession::new().unwrap();
        assert_eq!(load_keymap(&mut browser)["outcome"]["kind"], "loaded");
        let protected = browser
            .session
            .descriptor()
            .layers
            .iter()
            .find_map(|layer| {
                layer
                    .read_only_keys
                    .first()
                    .map(|key| (layer.id.clone(), key.clone()))
            })
            .unwrap();
        let before = browser.view();
        let rejected = send(
            &mut browser,
            json!({
                "type": "edit", "feature": "keymap",
                "change": {"layer": protected.0, "key": protected.1, "action": {"Key": 5}}
            }),
        );
        assert_eq!(rejected["ok"], false);
        assert_eq!(browser.view(), before);
    }

    #[test]
    fn failed_apply_retains_submitted_draft_and_requires_read() {
        let mut browser = BrowserSession::new().unwrap();
        assert_eq!(load_keymap(&mut browser)["outcome"]["kind"], "loaded");
        let descriptor = browser.session.descriptor();
        let (layer, key) = descriptor
            .layers
            .iter()
            .find_map(|layer| {
                descriptor
                    .keys
                    .iter()
                    .find(|key| descriptor.key_is_writable(&layer.id, &key.id))
                    .map(|key| (layer.id.clone(), key.id.clone()))
            })
            .unwrap();
        let action = descriptor
            .actions
            .iter()
            .map(|choice| &choice.action)
            .find(|action| !matches!(action, Action::Key(4) | Action::Opaque { .. }))
            .unwrap()
            .clone();
        let edited = send(
            &mut browser,
            json!({
                "type": "edit", "feature": "keymap",
                "change": {"layer": layer, "key": key, "action": action}
            }),
        );
        assert_eq!(edited["ok"], true);
        assert_eq!(edited["view"]["keymap"]["dirty"], true);
        let apply = send(&mut browser, json!({"type": "apply", "feature": "keymap"}));
        assert_eq!(apply["ok"], true);
        let command = &apply["command"];
        let completion = json!({
            "generation": command["generation"],
            "operation": command["operation"],
            "payload": {"Keymap": {"Apply": {"Err": ApplyFailure {
                message: "simulated write failure".into(),
                recovery: byakko_core::contract::Recovery::Verified,
            }}}}
        });
        let result: Value = serde_json::from_str(&browser.accept(&completion.to_string())).unwrap();
        assert_eq!(result["outcome"]["kind"], "failed");
        assert_eq!(result["view"]["keymap"]["dirty"], true);
        assert!(result["view"]["keymap"]["submitted"].is_null());
        assert!(result["view"]["keymap"]["status"]["Unverified"].is_object());
    }

    #[test]
    fn macro_save_and_assign_continues_through_core_commands() {
        let mut browser = BrowserSession::new().unwrap();
        assert_eq!(load_keymap(&mut browser)["outcome"]["kind"], "loaded");
        let slot = browser.session.macros().unwrap().slot().to_owned();
        let backend_id = browser.session.descriptor().backend_id.clone();
        let read = send(&mut browser, json!({"type": "read", "feature": "macro"}));
        let command = &read["command"];
        let snapshot = macros::Snapshot {
            backend_id,
            slot: slot.clone(),
            revision: vec![1],
            content: macros::Content::Editable(macros::Program {
                repeat_count: 1,
                events: vec![],
            }),
        };
        let loaded = json!({
            "generation": command["generation"], "operation": command["operation"],
            "payload": {"Macro": {"slot": slot, "result": {"Read": {"Ok": snapshot}}}}
        });
        let loaded: Value = serde_json::from_str(&browser.accept(&loaded.to_string())).unwrap();
        assert_eq!(loaded["outcome"]["kind"], "macroLoaded");
        let exported = send(
            &mut browser,
            json!({"type": "exportMacroDocument", "name": "Browser test", "binding": "counted"}),
        );
        assert_eq!(exported["ok"], true);
        let imported = send(
            &mut browser,
            json!({"type": "importMacroDocument", "document": exported["outcome"]["document"]}),
        );
        assert_eq!(imported["outcome"]["name"], "Browser test");
        let edit = send(
            &mut browser,
            json!({
                "type": "edit", "feature": "macro",
                "change": {"Insert": {"at": 0, "event": {"action": {"Key": {"usage": 4, "pressed": true}}, "delay_ms": 5}}}
            }),
        );
        assert_eq!(edit["ok"], true);
        let descriptor = browser.session.descriptor();
        let (layer, key) = descriptor
            .layers
            .iter()
            .find_map(|layer| {
                descriptor
                    .keys
                    .iter()
                    .find(|key| descriptor.key_is_writable(&layer.id, &key.id))
                    .map(|key| (layer.id.clone(), key.id.clone()))
            })
            .unwrap();
        let assign = send(
            &mut browser,
            json!({
                "type": "saveAndAssignMacro", "layer": layer, "key": key, "binding": "counted"
            }),
        );
        assert_eq!(assign["ok"], true);
        let macro_command = &assign["command"];
        let mut applied_macro = macro_command["payload"]["Macro"]["Apply"]["expected"].clone();
        applied_macro["content"] =
            json!({"Editable": macro_command["payload"]["Macro"]["Apply"]["desired"]});
        let macro_done = json!({
            "generation": macro_command["generation"], "operation": macro_command["operation"],
            "payload": {"Macro": {"slot": slot, "result": {"Apply": {"Ok": applied_macro}}}}
        });
        let next: Value = serde_json::from_str(&browser.accept(&macro_done.to_string())).unwrap();
        assert_eq!(next["outcome"]["kind"], "continue");
        let keymap_command = &next["command"];
        let mut applied_keymap: State =
            parse(keymap_command["payload"]["Keymap"]["Apply"]["expected"].clone()).unwrap();
        let changes: Vec<keymap::Change> =
            parse(keymap_command["payload"]["Keymap"]["Apply"]["desired"].clone()).unwrap();
        for change in changes {
            applied_keymap
                .bindings
                .get_mut(&change.layer)
                .unwrap()
                .insert(change.key, change.action);
        }
        let keymap_done = json!({
            "generation": keymap_command["generation"], "operation": keymap_command["operation"],
            "payload": {"Keymap": {"Apply": {"Ok": applied_keymap}}}
        });
        let result: Value =
            serde_json::from_str(&browser.accept(&keymap_done.to_string())).unwrap();
        assert_eq!(result["outcome"]["kind"], "assignmentSucceeded");
        assert_eq!(result["view"]["keymap"]["dirty"], false);
        assert_eq!(result["view"]["macros"]["editor"]["dirty"], false);
    }

    #[test]
    fn lighting_edit_uses_shared_semantic_white_and_core_command() {
        let mut browser = BrowserSession::new().unwrap();
        let _ = send(&mut browser, json!({"type": "connect"}));
        let read = send(&mut browser, json!({"type": "read", "feature": "lighting"}));
        let command = &read["command"];
        let mut raw = [0u8; 64];
        raw[..8].copy_from_slice(&[0x87, 1, 0, 4, 7, 250, 255, 250]);
        let snapshot = lighting_adapter::from_bytes(&raw).unwrap();
        let completion = json!({
            "generation": command["generation"], "operation": command["operation"],
            "payload": {"Lighting": {"Read": {"Ok": snapshot}}}
        });
        let loaded: Value = serde_json::from_str(&browser.accept(&completion.to_string())).unwrap();
        assert_eq!(loaded["outcome"]["kind"], "lightingLoaded");
        assert_eq!(
            loaded["view"]["lighting"]["editor"]["draft"]["color"],
            json!({"Rgb": [255, 255, 255]})
        );
        let edit = send(
            &mut browser,
            json!({
                "type": "edit", "feature": "lighting", "change": {"Color": {"Rgb": [1, 2, 3]}}
            }),
        );
        assert_eq!(edit["ok"], true);
        let apply = send(
            &mut browser,
            json!({"type": "apply", "feature": "lighting"}),
        );
        assert_eq!(apply["ok"], true);
        assert_eq!(
            apply["command"]["payload"]["Lighting"]["Apply"]["desired"]["color"],
            json!({"Rgb": [1, 2, 3]})
        );
    }

    #[test]
    fn stored_host_lighting_can_select_an_onboard_effect_without_a_draft() {
        let mut browser = BrowserSession::new().unwrap();
        let _ = send(&mut browser, json!({"type": "connect"}));
        let read = send(&mut browser, json!({"type": "read", "feature": "lighting"}));
        let command = &read["command"];
        let mut raw = [0u8; 64];
        raw[..8].copy_from_slice(&[0x87, 21, 0, 0, 7, 0, 0, 0]);
        let snapshot = lighting_adapter::from_bytes(&raw).unwrap();
        assert_eq!(
            snapshot.content,
            byakko_core::model::lighting::Content::HostActive {
                mode_id: "screen-average".into()
            }
        );
        let completion = json!({
            "generation": command["generation"], "operation": command["operation"],
            "payload": {"Lighting": {"Read": {"Ok": snapshot}}}
        });
        let loaded: Value = serde_json::from_str(&browser.accept(&completion.to_string())).unwrap();
        let editor = &loaded["view"]["lighting"]["editor"];
        assert!(editor["draft"].is_null());
        assert_eq!(editor["canEdit"], false);
        assert_eq!(editor["canSelectEffect"], true);

        let rejected = send(
            &mut browser,
            json!({
                "type": "edit", "feature": "lighting", "change": {"Brightness": 2}
            }),
        );
        assert_eq!(rejected["ok"], false);
        let selected = send(
            &mut browser,
            json!({
                "type": "edit", "feature": "lighting", "change": {"Effect": "1"}
            }),
        );
        assert_eq!(selected["ok"], true);
        assert_eq!(
            selected["view"]["lighting"]["editor"]["draft"]["effect"],
            "1"
        );
        assert_eq!(selected["view"]["lighting"]["editor"]["canEdit"], true);
        assert_eq!(
            selected["view"]["lighting"]["editor"]["canSelectEffect"],
            true
        );
    }

    #[test]
    fn opaque_lighting_cannot_select_an_effect() {
        let mut browser = BrowserSession::new().unwrap();
        let _ = send(&mut browser, json!({"type": "connect"}));
        let read = send(&mut browser, json!({"type": "read", "feature": "lighting"}));
        let command = &read["command"];
        let mut raw = [0u8; 64];
        raw[0] = 0x87;
        raw[1] = 255;
        let snapshot = lighting_adapter::from_bytes(&raw).unwrap();
        let completion = json!({
            "generation": command["generation"], "operation": command["operation"],
            "payload": {"Lighting": {"Read": {"Ok": snapshot}}}
        });
        let loaded: Value = serde_json::from_str(&browser.accept(&completion.to_string())).unwrap();
        let editor = &loaded["view"]["lighting"]["editor"];
        assert!(editor["draft"].is_null());
        assert_eq!(editor["canEdit"], false);
        assert_eq!(editor["canSelectEffect"], false);
        let rejected = send(
            &mut browser,
            json!({
                "type": "edit", "feature": "lighting", "change": {"Effect": "1"}
            }),
        );
        assert_eq!(rejected["ok"], false);
    }

    #[test]
    fn archive_capture_exports_exact_native_json_and_retains_dirty_edit() {
        let mut browser = BrowserSession::new().unwrap();
        assert_eq!(
            send(&mut browser, json!({"type":"exportArchive"}))["ok"],
            false
        );
        assert_eq!(load_keymap(&mut browser)["outcome"]["kind"], "loaded");
        let descriptor = browser.session.descriptor();
        let layer = descriptor.layers[0].id.clone();
        let key = descriptor
            .keys
            .iter()
            .find(|key| descriptor.key_is_writable(&layer, &key.id))
            .unwrap()
            .id
            .clone();
        let edited = send(
            &mut browser,
            json!({
                "type":"edit", "feature":"keymap",
                "change":{"layer":layer,"key":key,"action":{"Key":5}}
            }),
        );
        assert_eq!(edited["view"]["keymap"]["dirty"], true);

        let capture = send(&mut browser, json!({"type":"captureArchive"}));
        assert_eq!(capture["ok"], true);
        assert_eq!(capture["view"]["archive"]["canCapture"], false);
        assert_eq!(capture["view"]["archive"]["canExport"], false);
        assert_eq!(
            send(&mut browser, json!({"type":"exportArchive"}))["ok"],
            false
        );
        let command = &capture["command"];
        let raw = archive_fixture();
        let completion = json!({
            "generation":command["generation"], "operation":command["operation"],
            "payload":{"Archive":{"Read":{"Ok":raw}}}
        });
        let loaded: Value = serde_json::from_str(&browser.accept(&completion.to_string())).unwrap();
        assert_eq!(loaded["outcome"]["kind"], "archiveCaptured");
        assert_eq!(loaded["view"]["keymap"]["dirty"], true);
        assert_eq!(loaded["view"]["archive"]["status"]["kind"], "ready");
        assert_eq!(loaded["view"]["archive"]["canExport"], true);

        let exported = send(&mut browser, json!({"type":"exportArchive"}));
        assert_eq!(exported["outcome"]["kind"], "archiveExported");
        let document = exported["outcome"]["document"].as_str().unwrap();
        assert_eq!(document.as_bytes(), archive_fixture().bytes);
        let value: Value = serde_json::from_str(document).unwrap();
        assert_eq!(value["format"], "byakko-configuration");
        assert_eq!(value["macros"].as_array().unwrap().len(), 50);
    }

    #[test]
    fn archive_failed_new_capture_and_reconnect_retain_prior_export() {
        let mut browser = BrowserSession::new().unwrap();
        assert_eq!(send(&mut browser, json!({"type":"connect"}))["ok"], true);
        let command = send(&mut browser, json!({"type":"captureArchive"}))["command"].clone();
        let original = archive_fixture();
        let result = json!({
            "generation":command["generation"],"operation":command["operation"],
            "payload":{"Archive":{"Read":{"Ok":original}}}
        });
        browser.accept(&result.to_string());
        let retry = send(&mut browser, json!({"type":"captureArchive"}));
        assert_eq!(retry["ok"], true);
        let command = &retry["command"];
        let failed = json!({
            "generation":command["generation"],"operation":command["operation"],
            "payload":{"Archive":{"Read":{"Err":"simulated read failure"}}}
        });
        let failed: Value = serde_json::from_str(&browser.accept(&failed.to_string())).unwrap();
        assert_eq!(failed["outcome"]["kind"], "archiveCaptureFailed");
        assert_eq!(failed["view"]["archive"]["status"]["kind"], "failed");
        assert_eq!(failed["view"]["archive"]["canExport"], true);
        assert_eq!(send(&mut browser, json!({"type":"disconnect"}))["ok"], true);
        let offline = send(&mut browser, json!({"type":"exportArchive"}));
        assert_eq!(offline["ok"], true);
        assert_eq!(
            offline["outcome"]["document"].as_str().unwrap().as_bytes(),
            archive_fixture().bytes
        );
        assert_eq!(send(&mut browser, json!({"type":"connect"}))["ok"], true);
        let pending = send(&mut browser, json!({"type":"captureArchive"}));
        assert_eq!(pending["ok"], true);
        assert_eq!(send(&mut browser, json!({"type":"disconnect"}))["ok"], true);
        let stale = json!({
            "generation":pending["command"]["generation"],
            "operation":pending["command"]["operation"],
            "payload":{"Archive":{"Read":{"Ok":archive_fixture()}}}
        });
        let ignored: Value = serde_json::from_str(&browser.accept(&stale.to_string())).unwrap();
        assert_eq!(ignored["outcome"]["kind"], "ignored");
        assert_eq!(ignored["view"]["archive"]["status"]["kind"], "failed");
        assert_eq!(
            send(&mut browser, json!({"type":"exportArchive"}))["ok"],
            true
        );
    }
}
