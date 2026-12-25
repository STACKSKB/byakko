use super::*;
use iced::futures::{FutureExt, StreamExt};
use iced_runtime::{Action, task::into_stream};
use serde_json::Value;

pub(super) fn snapshot(app: &App) -> Value {
    let bytes =
        crate::controller::diagnostics::report(&app.session, &app.link, app.host.last_run())
            .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn session_export_works_without_a_keyboard_and_never_replaces_a_file() {
    let (mut app, calls) = disconnected_feature_app(false);
    let directory = file_test_directory("diagnostic-session");
    let first = directory.join("byakko-session-1.json");
    std::fs::write(&first, b"keep").unwrap();
    let _ = app.update(Message::Page(Page::Archive));
    let _ = app.update(Message::Files(files::Message::ArchivePath(
        directory.to_string_lossy().into(),
    )));
    let mut messages = notifications::click_text(&app, "Save session report");
    assert_eq!(messages.len(), 1);
    let mut stream = into_stream(app.update(messages.remove(0))).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.files.busy() {
        assert!(Instant::now() < deadline);
        if let Some(Some(Action::Output(message))) = stream.next().now_or_never() {
            let _ = app.update(message);
        }
        std::thread::yield_now();
    }
    let saved = directory.join("byakko-session-2.json");
    assert_eq!(app.files.form.saved_report.as_ref(), Some(&saved));
    assert!(app.files.form.saved_capture.is_none());
    assert_eq!(std::fs::read(first).unwrap(), b"keep");
    let bytes = std::fs::read_to_string(saved).unwrap();
    assert!(!bytes.contains("diagnostic-session"));
    let report: Value = serde_json::from_str(&bytes).unwrap();
    assert_eq!(report["format"], "byakko-session-report");
    assert_eq!(report["current"]["connected"], false);
    assert_eq!(report["current"]["configuration_capture"], "empty");
    assert!(report["last_follow_attempt"].is_null());
    assert!(calls.lock().unwrap().is_empty());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn session_reports_omit_hid_ids_and_local_names() {
    let mut h = DiscoveryApp::new(false);
    h.observe(ready("private-device-id"));
    assert_eq!(h.app.link.selected(), Some("private-device-id"));
    h.app
        .files
        .form
        .names
        .insert("slot".into(), "private-name".into());
    let report = snapshot(&h.app);
    assert_eq!(report["current"]["selected_transport"], "Wired USB");
    assert!(!report.to_string().contains("private-"));
}
