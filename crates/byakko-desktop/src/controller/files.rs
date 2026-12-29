//! One local file job at a time. Core validates imported programs; files never write HID.
use crate::form::files::{Form, GalleryKind, GalleryMessage, GalleryOperation, Operation};
use byakko_core::editor::picture::Colors;
use byakko_core::{
    model::macros::{Choice, Document},
    session::{Connection, Session},
};
use byakko_devices::{
    nia87::artwork,
    storage::{self, gallery},
};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Ticket {
    id: u64,
    connection: Connection,
    operation: Operation,
    slot: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Value {
    Keys(byakko_core::editor::keymap_presets::KeyPreset),
    Picture {
        colors: Colors,
        context: Vec<u8>,
    },
    GalleryPicture {
        look: gallery::SavedLook,
        context: Vec<u8>,
    },
    Gallery(gallery::Catalog),
    GalleryEdited {
        catalog: gallery::Catalog,
        selected: Option<String>,
        notice: String,
    },
    Imported(Document),
    Labels(Option<BTreeMap<String, String>>),
    SavedLabels(BTreeMap<String, String>),
    Exported,
    CaptureSaved(PathBuf),
    ReportSaved(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Completion {
    pub ticket: Ticket,
    pub result: Result<Value, String>,
}

pub enum Accepted {
    Picture(Colors),
    GalleryPicture(gallery::SavedLook),
    Imported(String),
    Finished(String),
}

type Work = Box<dyn FnOnce() -> Result<Value, String> + Send>;

pub struct Job {
    ticket: Ticket,
    work: Work,
}
impl Job {
    pub fn run(self) -> Completion {
        Completion {
            ticket: self.ticket,
            result: (self.work)(),
        }
    }
    pub fn task(self) -> iced::Task<Completion> {
        let ticket = self.ticket.clone();
        let (send, receive) = iced::futures::channel::oneshot::channel();
        if let Err(error) = std::thread::Builder::new()
            .name("byakko-file".into())
            .spawn(move || {
                let _ = send.send(self.run());
            })
        {
            return iced::Task::done(Completion {
                ticket,
                result: Err(error.to_string()),
            });
        }
        iced::Task::perform(
            async move {
                receive.await.unwrap_or_else(|_| Completion { ticket, result: Err("File worker stopped without a result. Check the destination before retrying an export.".into()) })
            },
            |completion| completion,
        )
    }
}

pub struct Files {
    pub form: Form,
    pending: Option<Ticket>,
    next: u64,
    labels_directory: Option<PathBuf>,
    labels_loaded: bool,
    gallery_directory: Option<PathBuf>,
}

impl Files {
    pub fn new(session: &Session, data_directory: Option<PathBuf>) -> Self {
        let names: BTreeMap<_, _> = session
            .macros()
            .into_iter()
            .flat_map(|editor| editor.capabilities().slots.iter())
            .map(|slot| (slot.id.clone(), slot.label.clone()))
            .collect();
        let gallery_directory = data_directory.as_ref().map(|root| {
            root.join("galleries")
                .join(&session.descriptor().backend_id)
        });
        let labels_directory = data_directory.map(|root| {
            root.join("macro-labels")
                .join(&session.descriptor().backend_id)
        });
        Self {
            form: Form {
                saved_names: names.clone(),
                names,
                gallery_available: gallery_directory.is_some(),
                ..Form::default()
            },
            pending: None,
            next: 0,
            labels_loaded: labels_directory.is_none(),
            labels_directory,
            gallery_directory,
        }
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn needs_labels(&self) -> bool {
        !self.labels_loaded && !self.form.names.is_empty()
    }
    pub fn can_save_labels(&self) -> bool {
        self.labels_directory.is_some()
    }

    pub fn gallery_message(
        &mut self,
        kind: GalleryKind,
        message: GalleryMessage,
    ) -> Option<Operation> {
        let loaded = self.form.gallery.is_some();
        let valid_selection = match &message {
            GalleryMessage::Select(name) => self
                .form
                .gallery
                .as_ref()
                .is_some_and(|catalog| catalog.contains(kind, name)),
            _ => true,
        };
        let form = self.form.gallery_form_mut(kind);
        match message {
            GalleryMessage::Toggle => {
                form.expanded = !form.expanded;
                if !form.expanded {
                    form.deleting = None;
                }
                if form.expanded && !loaded && self.gallery_directory.is_some() {
                    return Some(Operation::Gallery(GalleryOperation::Load));
                }
            }
            GalleryMessage::Name(name) => form.name = name,
            GalleryMessage::Select(name) if valid_selection => form.select(Some(name)),
            GalleryMessage::AskDelete => form.deleting.clone_from(&form.selected),
            GalleryMessage::CancelDelete => form.deleting = None,
            GalleryMessage::Select(_) => {}
        }
        None
    }

    pub fn begin(
        &mut self,
        operation: Operation,
        session: &Session,
        picture: &crate::form::picture::Form,
        report: impl FnOnce() -> Result<Vec<u8>, String>,
    ) -> Result<Job, String> {
        if self.busy() || session.busy() || session.recording() {
            return Err("Finish the current operation before file work".into());
        }
        let slot = session.macros().map(|editor| editor.slot().to_owned());
        let work: Work = match operation {
            Operation::ImportKeys => {
                let path = path(&self.form.preset_path)?;
                Box::new(move || storage::load_json(&path, 64 * 1024).map(Value::Keys))
            }
            Operation::ExportKeys => {
                let path = path(&self.form.preset_path)?;
                let preset = session.key_preset()?;
                Box::new(move || storage::save_new_json(&path, &preset).map(|()| Value::Exported))
            }
            Operation::ImportPicture | Operation::ExportPicture => {
                let editor = session
                    .picture()
                    .filter(|editor| {
                        editor.capabilities().backend_id == "nia87"
                            && editor.draft().is_some()
                            && editor.status() == &byakko_core::editor::Status::Ready
                    })
                    .ok_or("Load per-key colors first")?;
                let path = path(&self.form.picture_path)?;
                if !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                {
                    return Err("Enter a file path ending in .png".into());
                }
                if operation == Operation::ImportPicture {
                    if picture.has_preview() {
                        return Err("Apply or revert the current preview first".into());
                    }
                    let context = editor
                        .baseline()
                        .ok_or("Read colors first")?
                        .context_revision
                        .clone();
                    Box::new(move || {
                        let bytes = storage::read_bytes(&path, artwork::MAX_BYTES as u64)?;
                        Ok(Value::Picture {
                            colors: artwork::decode(&bytes)?,
                            context,
                        })
                    })
                } else {
                    let colors = picture.display_colors(editor);
                    Box::new(move || {
                        storage::write_new(&path, &artwork::encode(&colors)?)?;
                        Ok(Value::Exported)
                    })
                }
            }
            Operation::ImportMacro => {
                let editor = session.macros().ok_or("Macros are unavailable")?;
                if editor.status() != &byakko_core::editor::Status::Ready
                    || editor.draft().is_none()
                {
                    return Err("Read an editable macro slot before importing".into());
                }
                let path = path(&self.form.macro_path)?;
                Box::new(move || storage::macros::load(&path).map(Value::Imported))
            }
            Operation::ExportMacro => {
                let slot = slot.as_deref().ok_or("Macros are unavailable")?;
                let document = session.export_macro_document(
                    self.form.name(slot).into(),
                    self.form.bindings.get(slot).cloned(),
                )?;
                let path = path(&self.form.macro_path)?;
                Box::new(move || {
                    storage::macros::save_new(&path, &document).map(|()| Value::Exported)
                })
            }
            Operation::LoadLabels | Operation::SaveLabels => {
                let directory = self
                    .labels_directory
                    .clone()
                    .ok_or("Local name storage is unavailable")?;
                let editor = session.macros().ok_or("Macros are unavailable")?;
                let backend = editor.capabilities().backend_id.clone();
                let slots: Vec<Choice> = editor.capabilities().slots.clone();
                if operation == Operation::LoadLabels {
                    Box::new(move || {
                        storage::labels::load_latest(&directory, &backend, &slots)
                            .map(Value::Labels)
                    })
                } else {
                    let names = self.form.names.clone();
                    Box::new(move || {
                        storage::labels::save_new(&directory, &backend, &slots, &names)
                            .map(|_| Value::SavedLabels(names))
                    })
                }
            }
            Operation::ExportReport | Operation::ExportArchive => {
                let input = self.form.archive_path.trim();
                let destination = (!input.is_empty()).then(|| PathBuf::from(input));
                if operation == Operation::ExportReport {
                    let bytes = report()?;
                    Box::new(move || {
                        storage::capture::save_report(destination.as_deref(), &bytes)
                            .map(Value::ReportSaved)
                    })
                } else {
                    let bytes = session
                        .archive()
                        .and_then(|capture| capture.captured())
                        .ok_or("Capture a configuration before exporting")?
                        .bytes
                        .clone();
                    Box::new(move || {
                        storage::capture::save(destination.as_deref(), &bytes)
                            .map(Value::CaptureSaved)
                    })
                }
            }
            Operation::Gallery(operation) => {
                let work = self.gallery_work(operation, session, picture);
                self.form.gallery_error = work.as_ref().err().cloned();
                work?
            }
        };
        self.next = self
            .next
            .checked_add(1)
            .ok_or("File operation ID exhausted")?;
        let ticket = Ticket {
            id: self.next,
            connection: session.connection().clone(),
            operation,
            slot,
        };
        self.pending = Some(ticket.clone());
        Ok(Job { ticket, work })
    }

    fn gallery_work(
        &self,
        operation: GalleryOperation,
        session: &Session,
        picture: &crate::form::picture::Form,
    ) -> Result<Work, String> {
        let directory = self
            .gallery_directory
            .clone()
            .ok_or("The per-user Byakko data folder is unavailable.")?;
        let kind = match operation {
            GalleryOperation::Load => {
                return Ok(Box::new(move || {
                    gallery::load(&directory).map(Value::Gallery)
                }));
            }
            GalleryOperation::Save(kind)
            | GalleryOperation::Stage(kind)
            | GalleryOperation::Rename(kind)
            | GalleryOperation::Delete(kind) => kind,
        };
        let catalog = self
            .form
            .gallery
            .as_ref()
            .ok_or("Load the gallery first.")?;
        let form = self.form.gallery_form(kind);
        let selected = || form.selected.clone().ok_or("Choose a saved item first.");
        let picture_editor = || {
            session
                .picture()
                .filter(|editor| {
                    editor.capabilities().backend_id == "nia87"
                        && editor.status() == &byakko_core::editor::Status::Ready
                        && editor.draft().is_some()
                })
                .ok_or("Load per-key colors first.")
        };
        let (edit, selected, notice) = match operation {
            GalleryOperation::Load => unreachable!("load handled without an open gallery"),
            GalleryOperation::Stage(_) => {
                let source = catalog
                    .entry(kind, &selected()?)
                    .ok_or("That saved item no longer exists. Reload the gallery.")?;
                let value = match source {
                    gallery::Entry::Configuration(preset) => Value::Keys(preset),
                    gallery::Entry::Lighting(look) => {
                        if picture.has_preview() {
                            return Err("Apply or revert the current preview first.".into());
                        }
                        let context = picture_editor()?
                            .baseline()
                            .ok_or("Read colors first.")?
                            .context_revision
                            .clone();
                        Value::GalleryPicture { look, context }
                    }
                };
                return Ok(Box::new(move || Ok(value)));
            }
            GalleryOperation::Save(_) => {
                let name = gallery::name(&form.name)?;
                let entry = match kind {
                    GalleryKind::Configuration => {
                        gallery::Entry::Configuration(session.key_preset()?)
                    }
                    GalleryKind::Lighting => {
                        gallery::Entry::Lighting(picture.saved_look(picture_editor()?)?)
                    }
                };
                (
                    gallery::Edit::Create {
                        name: name.clone(),
                        entry,
                    },
                    Some(name),
                    "Saved a new item to this gallery.",
                )
            }
            GalleryOperation::Rename(_) => {
                let from = selected()?;
                let to = gallery::name(&form.name)?;
                (
                    gallery::Edit::Rename {
                        kind,
                        from,
                        to: to.clone(),
                    },
                    Some(to),
                    "Saved item renamed.",
                )
            }
            GalleryOperation::Delete(_) => {
                let name = selected()?;
                if form.deleting.as_deref() != Some(&name) {
                    return Err("Confirm the item to delete first.".into());
                }
                (
                    gallery::Edit::Delete { kind, name },
                    None,
                    "Saved item deleted.",
                )
            }
        };
        let revision = catalog.revision();
        Ok(Box::new(move || {
            let catalog = gallery::save(&directory, revision, edit)?;
            Ok(Value::GalleryEdited {
                catalog,
                selected,
                notice: notice.into(),
            })
        }))
    }

    pub fn accept(
        &mut self,
        completion: Completion,
        session: &mut Session,
    ) -> Option<Result<Accepted, String>> {
        if self.pending.as_ref() != Some(&completion.ticket) {
            return None;
        }
        self.pending = None;
        if completion.ticket.operation == Operation::LoadLabels {
            self.labels_loaded = true;
        }
        if matches!(
            completion.ticket.operation,
            Operation::ImportMacro
                | Operation::ImportPicture
                | Operation::ImportKeys
                | Operation::Gallery(GalleryOperation::Stage(_))
        ) && completion.ticket.connection != *session.connection()
        {
            return Some(Err(
                "Connection changed during file work; no imported data was staged.".into(),
            ));
        }
        let result = completion.result.and_then(|value| match (completion.ticket.operation, value) {
            (Operation::ImportKeys | Operation::Gallery(GalleryOperation::Stage(GalleryKind::Configuration)), Value::Keys(preset)) => {
                session.stage_key_preset(preset)?;
                Ok(Accepted::Finished(if session.keymap().dirty() {
                    "Review the preset before saving assignments.".into()
                } else { "Assignments already match this preset.".into() }))
            }
            (Operation::ExportKeys, Value::Exported) => Ok(Accepted::Finished("Saved key preset to a new file.".into())),
            (Operation::ImportPicture, Value::Picture { colors, context }) => {
                if session.picture().and_then(|editor| editor.baseline()).is_none_or(|b| b.context_revision != context) {
                    return Err("Layer changed during PNG import. Load the selected layer and try again.".into());
                }
                Ok(Accepted::Picture(colors))
            }
            (Operation::Gallery(GalleryOperation::Stage(GalleryKind::Lighting)), Value::GalleryPicture { look, context }) => {
                if session.picture().and_then(|editor| editor.baseline()).is_none_or(|b| b.context_revision != context) {
                    return Err("Layer changed before preview. Load the selected layer and try again.".into());
                }
                Ok(Accepted::GalleryPicture(look))
            }
            (Operation::Gallery(GalleryOperation::Load), Value::Gallery(catalog)) => {
                for kind in [GalleryKind::Configuration, GalleryKind::Lighting] {
                    let form = self.form.gallery_form_mut(kind);
                    if form.selected.as_deref().is_some_and(|name| !catalog.contains(kind, name)) {
                        form.select(None);
                    }
                    form.deleting = None;
                }
                self.form.gallery = Some(catalog);
                Ok(Accepted::Finished("Local galleries loaded.".into()))
            }
            (
                Operation::Gallery(GalleryOperation::Save(kind) | GalleryOperation::Rename(kind) | GalleryOperation::Delete(kind)),
                Value::GalleryEdited { catalog, selected, notice },
            ) => {
                self.form.gallery = Some(catalog);
                self.form.gallery_form_mut(kind).select(selected);
                Ok(Accepted::Finished(notice))
            }
            (Operation::ExportPicture, Value::Exported) => Ok(Accepted::Finished("Saved per-key colors to a new PNG.".into())),
            (Operation::ImportMacro, Value::Imported(document)) => {
                let slot = completion.ticket.slot.ok_or("Macro import has no selected slot")?;
                if session.macros().is_none_or(|editor| editor.slot() != slot) {
                    return Err("Selected macro changed during import".into());
                }
                let metadata = session.stage_macro_document(&document)?;
                let binding = metadata.binding.filter(|id| {
                    document.backend_id == session.descriptor().backend_id
                        && session.macros().is_some_and(|editor| {
                            editor.capabilities().bindings.iter().any(|binding| {
                                binding.slot == slot && binding.id == *id
                            })
                        })
                });
                let dropped_binding = document.binding.is_some() && binding.is_none();
                self.form.names.insert(slot.clone(), metadata.name);
                match binding {
                    Some(binding) => { self.form.bindings.insert(slot, binding); }
                    None => { self.form.bindings.remove(&slot); }
                }
                Ok(Accepted::Imported(if dropped_binding {
                    "Imported draft. The source binding does not apply to this slot; choose a binding separately."
                } else { "Imported into the selected draft. Review before saving or assigning." }.into()))
            }
            (Operation::LoadLabels, Value::Labels(names)) => {
                if let Some(names) = names {
                    self.form.names = names;
                }
                self.form.saved_names = self.form.names.clone();
                Ok(Accepted::Finished("Local macro names loaded.".into()))
            }
            (Operation::SaveLabels, Value::SavedLabels(names)) => {
                self.form.saved_names = names;
                Ok(Accepted::Finished("Local macro names saved.".into()))
            }
            (Operation::ExportMacro, Value::Exported) => Ok(Accepted::Finished("Exported to a new file.".into())),
            (Operation::ExportArchive, Value::CaptureSaved(path)) => {
                let message = format!("Saved capture to {}", path.display());
                self.form.saved_capture = Some(path);
                Ok(Accepted::Finished(message))
            }
            (Operation::ExportReport, Value::ReportSaved(path)) => {
                let message = format!("Saved session report to {}", path.display());
                self.form.saved_report = Some(path);
                Ok(Accepted::Finished(message))
            }
            _ => Err("File worker returned a result for another operation".into()),
        });
        if matches!(completion.ticket.operation, Operation::Gallery(_)) {
            self.form.gallery_error = result.as_ref().err().cloned();
        }
        Some(result)
    }
}

fn path(input: &str) -> Result<PathBuf, String> {
    if input.trim().is_empty() {
        Err("Enter a local file path".into())
    } else {
        Ok(input.trim().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use byakko_core::{
        contract::{CompletionPayload, FeatureResult},
        model::macros::{Action, Event, Program},
        session::Outcome,
    };
    use byakko_devices::{Device, memory};
    use std::{
        fs,
        path::Path,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);
    fn directory() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "byakko-desktop-files-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        directory
    }
    fn session() -> Session {
        let mut device = memory::demo().unwrap();
        let mut session = device.session().unwrap();
        session.connect().unwrap();
        let command = session.read_macro().unwrap();
        let slot = session.macros().unwrap().slot().to_owned();
        assert_eq!(
            session.accept(byakko_core::contract::Completion {
                generation: command.generation,
                operation: command.operation,
                payload: CompletionPayload::Macro {
                    slot: slot.clone(),
                    result: FeatureResult::Read(device.read_macro(&slot))
                },
            }),
            Outcome::MacroLoaded
        );
        session
    }
    fn document() -> Document {
        Document {
            format_version: 2,
            backend_id: "memory".into(),
            source_slot: "Spare".into(),
            name: "Imported greeting".into(),
            binding: Some("play-Greeting".into()),
            program: Program {
                repeat_count: 2,
                events: vec![Event {
                    action: Action::Key {
                        usage: 5,
                        pressed: true,
                    },
                    delay_ms: 10,
                }],
            },
        }
    }
    fn import_job(files: &mut Files, session: &Session, path: &Path, document: &Document) -> Job {
        storage::macros::save_new(path, document).unwrap();
        files.form.macro_path = path.display().to_string();
        files
            .begin(
                Operation::ImportMacro,
                session,
                &Default::default(),
                || unreachable!(),
            )
            .unwrap()
    }
    fn accept(files: &mut Files, session: &mut Session, job: Job) -> Accepted {
        files
            .accept(job.run(), session)
            .expect("correlated result")
            .expect("successful file job")
    }

    #[test]
    fn real_import_stages_selected_draft_and_returns_source_metadata_without_selecting_it() {
        let mut session = session();
        let mut files = Files::new(&session, None);
        let original = session.macros().unwrap().baseline().cloned();
        let directory = directory();
        let document = document();
        let job = import_job(
            &mut files,
            &session,
            &directory.join("import.json"),
            &document,
        );
        assert!(files.busy());
        assert!(matches!(
            accept(&mut files, &mut session, job),
            Accepted::Imported(_)
        ));
        assert_eq!(session.macros().unwrap().slot(), "Greeting");
        assert_eq!(session.macros().unwrap().baseline(), original.as_ref());
        assert_eq!(session.macros().unwrap().draft(), Some(&document.program));
        assert_eq!(files.form.name("Greeting"), document.name);
        assert_eq!(files.form.name("Spare"), "Spare");
        assert_eq!(
            files.form.bindings.get("Greeting"),
            document.binding.as_ref()
        );
        assert!(files.form.labels_dirty());
        assert!(!files.busy());
        assert!(!session.busy());
    }

    #[test]
    fn cross_backend_portable_import_drops_source_binding_and_invalid_import_is_atomic() {
        let mut session = session();
        let mut files = Files::new(&session, None);
        let directory = directory();
        let mut portable = document();
        portable.backend_id = "portable-source".into();
        let job = import_job(
            &mut files,
            &session,
            &directory.join("portable.json"),
            &portable,
        );
        assert!(matches!(
            accept(&mut files, &mut session, job),
            Accepted::Imported(_)
        ));
        assert_eq!(session.macros().unwrap().draft(), Some(&portable.program));
        assert!(!files.form.bindings.contains_key("Greeting"));
        let draft = session.macros().unwrap().draft().cloned();
        let names = files.form.names.clone();
        let bindings = files.form.bindings.clone();
        let mut invalid = document();
        invalid.program.repeat_count = 0;
        invalid.name = "Must not replace".into();
        let job = import_job(&mut files, &session, &directory.join("zero.json"), &invalid);
        assert!(files.accept(job.run(), &mut session).unwrap().is_err());
        assert_eq!(session.macros().unwrap().draft(), draft.as_ref());
        assert_eq!(files.form.names, names);
        assert_eq!(files.form.bindings, bindings);
        let corrupt = directory.join("corrupt.json");
        fs::write(&corrupt, b"{").unwrap();
        files.form.macro_path = corrupt.display().to_string();
        let job = files
            .begin(
                Operation::ImportMacro,
                &session,
                &Default::default(),
                || unreachable!(),
            )
            .unwrap();
        assert!(files.accept(job.run(), &mut session).unwrap().is_err());
        assert_eq!(session.macros().unwrap().draft(), draft.as_ref());
        assert_eq!(files.form.names, names);
        assert!(!files.busy());
    }

    #[test]
    fn export_writes_captured_draft_once_and_success_survives_disconnect() {
        let mut session = session();
        let mut files = Files::new(&session, None);
        let directory = directory();
        let path = directory.join("export.json");
        files.form.macro_path = path.display().to_string();
        files.form.rename("Greeting", "Saved greeting".into());
        let draft = session.macros().unwrap().draft().cloned();
        let job = files
            .begin(
                Operation::ExportMacro,
                &session,
                &Default::default(),
                || unreachable!(),
            )
            .unwrap();
        let completion = job.run();
        session.disconnect().unwrap();
        assert!(matches!(
            files.accept(completion, &mut session).unwrap().unwrap(),
            Accepted::Finished(_)
        ));
        let stored = storage::macros::load(&path).unwrap();
        assert_eq!(stored.name, "Saved greeting");
        assert_eq!(stored.source_slot, "Greeting");
        assert_eq!(Some(&stored.program), draft.as_ref());
        let before = fs::read(&path).unwrap();
        files.form.rename("Greeting", "Must not replace".into());
        let job = files
            .begin(
                Operation::ExportMacro,
                &session,
                &Default::default(),
                || unreachable!(),
            )
            .unwrap();
        assert!(files.accept(job.run(), &mut session).unwrap().is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!files.busy());
    }

    #[test]
    fn stale_file_ticket_does_not_settle_live_job_and_connection_or_slot_change_rejects_import() {
        let mut session = session();
        let mut files = Files::new(&session, None);
        let directory = directory();
        let job = import_job(
            &mut files,
            &session,
            &directory.join("import.json"),
            &document(),
        );
        let completion = job.run();
        let mut stale = completion.clone();
        stale.ticket.id += 1;
        assert!(files.accept(stale, &mut session).is_none());
        assert!(files.busy());
        let names = files.form.names.clone();
        let draft = session.macros().unwrap().draft().cloned();
        session.disconnect().unwrap();
        session.connect().unwrap();
        assert!(files.accept(completion, &mut session).unwrap().is_err());
        assert_eq!(session.macros().unwrap().draft(), draft.as_ref());
        assert_eq!(files.form.names, names);
        assert!(!files.busy());

        let mut session = self::session();
        let job = import_job(
            &mut files,
            &session,
            &directory.join("changed-slot.json"),
            &document(),
        );
        session.select_macro("Spare").unwrap();
        assert!(files.accept(job.run(), &mut session).unwrap().is_err());
        assert_eq!(session.macros().unwrap().slot(), "Spare");
        assert!(session.macros().unwrap().draft().is_none());
        assert_eq!(files.form.names, names);
    }

    #[test]
    fn labels_load_and_save_real_snapshots_while_retaining_newer_local_names() {
        let mut session = session();
        let directory = directory();
        let mut files = Files::new(&session, Some(directory.clone()));
        assert!(files.needs_labels());
        let job = files
            .begin(
                Operation::LoadLabels,
                &session,
                &Default::default(),
                || unreachable!(),
            )
            .unwrap();
        accept(&mut files, &mut session, job);
        assert!(!files.needs_labels());
        assert!(!files.form.labels_dirty());
        files.form.rename("Greeting", "First".into());
        let job = files
            .begin(
                Operation::SaveLabels,
                &session,
                &Default::default(),
                || unreachable!(),
            )
            .unwrap();
        files.form.rename("Greeting", "Newer".into());
        accept(&mut files, &mut session, job);
        assert_eq!(files.form.name("Greeting"), "Newer");
        assert!(files.form.labels_dirty());
        assert_eq!(files.form.saved_names["Greeting"], "First");
        let mut reopened = Files::new(&session, Some(directory.clone()));
        let job = reopened
            .begin(
                Operation::LoadLabels,
                &session,
                &Default::default(),
                || unreachable!(),
            )
            .unwrap();
        accept(&mut reopened, &mut session, job);
        assert_eq!(reopened.form.name("Greeting"), "First");
        assert!(!reopened.form.labels_dirty());
        let job = files
            .begin(
                Operation::SaveLabels,
                &session,
                &Default::default(),
                || unreachable!(),
            )
            .unwrap();
        accept(&mut files, &mut session, job);
        assert!(!files.form.labels_dirty());
        let directory = files.labels_directory.as_ref().unwrap();
        let editor = session.macros().unwrap();
        assert_eq!(
            storage::labels::load_latest(
                directory,
                &editor.capabilities().backend_id,
                &editor.capabilities().slots
            )
            .unwrap()
            .unwrap()["Greeting"],
            "Newer"
        );
    }
}
