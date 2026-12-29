//! Native message and file-worker round trips without a keyboard.
use super::*;
use crate::form::files::{GalleryKind, GalleryMessage, GalleryOperation};
use byakko_core::{
    contract::FeatureResult,
    model::picture::{Content, Evidence, Snapshot},
};
use byakko_devices::nia87::looks::Look;
use iced::{Executor as _, futures::StreamExt};
use iced_runtime::{Action as IcedAction, task::into_stream};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn directory() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!(
            "native-gallery-test-{}-{stamp}",
            std::process::id()
        ))
}

fn gallery_app(directory: &Path) -> App {
    let model = byakko_devices::nia87::application::session().unwrap();
    let mut picture = model.picture().unwrap().capabilities().clone();
    picture.lighting_effect = None;
    let mut session = Session::new(model.descriptor().clone())
        .unwrap()
        .with_picture(picture.clone())
        .unwrap();
    session.connect().unwrap();
    let command = session.read().unwrap();
    let descriptor = session.descriptor();
    let bindings = descriptor
        .layers
        .iter()
        .map(|layer| {
            (
                layer.id.clone(),
                descriptor
                    .keys
                    .iter()
                    .map(|key| (key.id.clone(), Action::Disabled))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        session.accept(Completion {
            generation: command.generation,
            operation: command.operation,
            payload: CompletionPayload::Keymap(FeatureResult::Read(Ok(State {
                revision: vec![1],
                bindings,
            }))),
        }),
        Outcome::Loaded
    );

    let command = session.read_picture().unwrap();
    assert_eq!(
        session.accept(Completion {
            generation: command.generation,
            operation: command.operation,
            payload: CompletionPayload::Picture(FeatureResult::Read(Ok(Snapshot {
                backend_id: "nia87".into(),
                revision: vec![1],
                context_revision: vec![],
                evidence: Evidence::Readback,
                content: Content::Editable(
                    picture
                        .keys
                        .into_iter()
                        .map(|key| (key, [1, 2, 3]))
                        .collect()
                ),
            }))),
        }),
        Outcome::PictureLoaded
    );
    let mut app = App::new(
        session,
        Box::new(|_| panic!("gallery work must not attach a device")),
    );
    app.files = Files::new(&app.session, Some(directory.to_path_buf()));
    app
}

fn dispatch(app: &mut App, message: files::Message) {
    let task = app.update(Message::Files(message));
    if app.files.busy() {
        let mut actions = into_stream(task).expect("accepted file request must return a task");
        let executor = iced::executor::Default::new().unwrap();
        let Some(IcedAction::Output(completion @ Message::FileComplete(_))) =
            executor.block_on(actions.next())
        else {
            panic!("gallery task must finish through the file completion message");
        };
        let _ = app.update(completion);
    }
    assert!(!app.files.busy());
    assert!(!app.session.busy());
}

fn edit(app: &mut App, kind: GalleryKind, message: GalleryMessage) {
    dispatch(app, files::Message::Gallery(kind, message));
}

fn run(app: &mut App, operation: GalleryOperation) {
    dispatch(
        app,
        files::Message::Begin(files::Operation::Gallery(operation)),
    );
}

fn names(app: &App, kind: GalleryKind) -> Vec<String> {
    app.files.form.gallery.as_ref().unwrap().names(kind)
}

#[test]
fn configuration_gallery_persists_and_only_stages_assignments_for_review() {
    let directory = directory();
    let kind = GalleryKind::Configuration;
    let mut app = gallery_app(&directory);
    let _ = app.update(Message::Keys(keymap::Message::Pane(
        keymap::Pane::TypingPreset,
    )));
    let _ = app.update(Message::Keys(keymap::Message::StagePreset));
    let desired = app.session.keymap().draft().unwrap().clone();
    assert!(app.session.keymap().dirty());
    edit(&mut app, kind, GalleryMessage::Toggle);
    edit(&mut app, kind, GalleryMessage::Name(" Writing ".into()));
    run(&mut app, GalleryOperation::Save(kind));
    assert_eq!(names(&app, kind), ["Writing"]);
    assert_eq!(app.session.keymap().draft(), Some(&desired));

    run(&mut app, GalleryOperation::Stage(kind));
    assert!(app.notice.contains("Save or revert"));
    edit(&mut app, kind, GalleryMessage::Name("writing".into()));
    run(&mut app, GalleryOperation::Save(kind));
    assert!(app.notice.contains("already uses that name"));
    assert_eq!(names(&app, kind), ["Writing"]);

    let mut reopened = gallery_app(&directory);
    edit(&mut reopened, kind, GalleryMessage::Toggle);
    edit(
        &mut reopened,
        kind,
        GalleryMessage::Select("Writing".into()),
    );
    let baseline = reopened.session.keymap().baseline().unwrap().clone();
    run(&mut reopened, GalleryOperation::Stage(kind));
    assert_eq!(reopened.session.keymap().baseline(), Some(&baseline));
    assert_eq!(reopened.session.keymap().draft(), Some(&desired));
    assert!(reopened.session.keymap().dirty());

    edit(&mut reopened, kind, GalleryMessage::Name("Work".into()));
    run(&mut reopened, GalleryOperation::Rename(kind));
    assert_eq!(names(&reopened, kind), ["Work"]);
    edit(&mut app, kind, GalleryMessage::AskDelete);
    run(&mut app, GalleryOperation::Delete(kind));
    assert!(app.notice.contains("changed on disk"));
    run(&mut app, GalleryOperation::Load);
    assert_eq!(names(&app, kind), ["Work"]);
    assert!(app.files.form.gallery_form(kind).selected.is_none());

    run(&mut reopened, GalleryOperation::Delete(kind));
    assert!(reopened.notice.contains("Confirm"));
    edit(&mut reopened, kind, GalleryMessage::AskDelete);
    edit(&mut reopened, kind, GalleryMessage::CancelDelete);
    run(&mut reopened, GalleryOperation::Delete(kind));
    assert!(reopened.notice.contains("Confirm"));
    edit(&mut reopened, kind, GalleryMessage::AskDelete);
    run(&mut reopened, GalleryOperation::Delete(kind));
    assert!(names(&reopened, kind).is_empty());
    run(&mut app, GalleryOperation::Load);
    assert!(names(&app, kind).is_empty());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn lighting_gallery_restores_the_exact_preview_colors_and_brush_locally() {
    let directory = directory();
    let kind = GalleryKind::Lighting;
    let mut app = gallery_app(&directory);
    let _ = app.update(Message::Picture(picture::Message::Preview(Look::Rainbow)));
    let key = app.session.picture().unwrap().capabilities().keys[0].clone();
    let _ = app.update(Message::Picture(picture::Message::Mode(
        picture::Mode::Paint,
    )));
    let _ = app.update(Message::Picture(picture::Message::Brush([7, 9, 11])));
    let _ = app.update(Message::Picture(picture::Message::Paint(key.clone())));
    let _ = app.update(Message::Picture(picture::Message::RandomColor(true)));
    let expected = app.picture.display_colors(app.session.picture().unwrap());
    assert_eq!(expected[&key], [7, 9, 11]);

    edit(&mut app, kind, GalleryMessage::Toggle);
    edit(&mut app, kind, GalleryMessage::Name("Test look".into()));
    run(&mut app, GalleryOperation::Save(kind));
    assert_eq!(names(&app, kind), ["Test look"]);
    run(&mut app, GalleryOperation::Stage(kind));
    assert!(app.notice.contains("revert the current preview"));

    let mut reopened = gallery_app(&directory);
    let device_colors = reopened.session.picture().unwrap().draft().unwrap().clone();
    edit(&mut reopened, kind, GalleryMessage::Toggle);
    edit(
        &mut reopened,
        kind,
        GalleryMessage::Select("Test look".into()),
    );
    run(&mut reopened, GalleryOperation::Stage(kind));
    let editor = reopened.session.picture().unwrap();
    assert_eq!(reopened.picture.display_colors(editor), expected);
    assert_eq!(reopened.picture.color(editor), Some([7, 9, 11]));
    assert!(reopened.picture.random_color);
    assert_eq!(editor.draft(), Some(&device_colors));
    assert!(!editor.dirty());
    let _ = reopened.update(Message::Picture(picture::Message::RevertPreview));
    assert_eq!(
        reopened
            .picture
            .display_colors(reopened.session.picture().unwrap()),
        device_colors,
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn unreadable_gallery_remains_unchanged_and_can_be_reloaded() {
    let directory = directory();
    let kind = GalleryKind::Configuration;
    let mut app = gallery_app(&directory);
    edit(&mut app, kind, GalleryMessage::Toggle);
    edit(&mut app, kind, GalleryMessage::Name("Example".into()));
    run(&mut app, GalleryOperation::Save(kind));
    let file = directory
        .join("galleries")
        .join("nia87")
        .join("gallery.json");
    let original = fs::read(&file).unwrap();
    fs::write(&file, b"{broken").unwrap();

    edit(&mut app, kind, GalleryMessage::Name("Unsaved".into()));
    run(&mut app, GalleryOperation::Save(kind));
    assert!(
        app.files
            .form
            .gallery_error
            .as_deref()
            .unwrap()
            .contains("Could not read gallery")
    );
    assert_eq!(names(&app, kind), ["Example"]);
    assert_eq!(fs::read(&file).unwrap(), b"{broken");

    fs::write(&file, original).unwrap();
    run(&mut app, GalleryOperation::Load);
    assert!(app.files.form.gallery_error.is_none());
    assert_eq!(names(&app, kind), ["Example"]);
    fs::remove_dir_all(directory).unwrap();
}
