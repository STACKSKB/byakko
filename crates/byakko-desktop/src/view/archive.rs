//! The public archive workflow is diagnostic capture and export only.
use crate::widget::controls::text_input;
use crate::widget::focus_button::button;
use crate::{
    form::files::{Form, Message, Operation},
    widget::panels::{self, UiStyle},
};
use byakko_core::library::archive::{Capture, CaptureProblem, CaptureStatus};
use iced::{
    Element,
    widget::{column, row, text},
};

pub fn view<'a>(
    form: &'a Form,
    capture: &'a Capture,
    idle: bool,
    connected: bool,
    firmware: Option<String>,
    style: &'a UiStyle,
) -> Element<'a, Message> {
    let mut content = column![
        text(match firmware {
            Some(details) => format!("Byakko {} · {details}", env!("CARGO_PKG_VERSION")),
            None => concat!("Byakko ", env!("CARGO_PKG_VERSION")).to_owned(),
        }),
        text("Save to an existing folder or enter a new file path. Leave blank to use Byakko’s captures folder."),
        text_input("Folder or new file path (optional)", &form.archive_path).on_input_maybe(idle.then_some(Message::ArchivePath)),
        text("Session report").size(style.type_scale.section_title),
        text("For lighting issues, stop Follow before saving. Includes connection, lighting settings and the last Follow attempt. No audio, screen images, key bindings or macros."),
        button("Save session report").on_press_maybe(idle.then_some(Message::Begin(Operation::ExportReport))),
    ].spacing(style.spacing.m);
    if let Some(path) = &form.saved_report {
        content = content.push(text(format!("Last report saved to {}", path.display())));
    }
    content = content.extend([
        text("Diagnostic capture")
            .size(style.type_scale.section_title)
            .into(),
        text("Includes stored key bindings and macros. Staged edits are excluded.").into(),
        row![
            button("Capture current")
                .on_press_maybe((idle && connected).then_some(Message::Capture)),
            button("Save captured file").on_press_maybe(
                (idle && capture.captured().is_some())
                    .then_some(Message::Begin(Operation::ExportArchive))
            ),
        ]
        .spacing(style.spacing.s)
        .wrap()
        .into(),
        text("Whole-configuration restore is unavailable in this alpha.").into(),
    ]);
    if let Some(archive) = capture.captured() {
        if capture.capabilities().reset_format_id.as_ref() == Some(&archive.format_id) {
            content = content.push(text("Pre-reset backup includes all three lighting layers."));
        }
        content = content.push(text(format!(
            "Last successful capture: {} bytes",
            archive.bytes.len()
        )));
        content = content.push(text(match &form.saved_capture {
            Some(path) => format!("Saved to {}", path.display()),
            None => "In memory only. Save before closing Byakko.".to_owned(),
        }));
    }
    if let CaptureStatus::Failed(problem) = capture.status() {
        let reason = match problem {
            CaptureProblem::Capture(reason) | CaptureProblem::InvalidResult(reason) => reason,
        };
        content = content.push(text(format!(
            "The latest capture failed: {reason}. Any earlier capture is retained."
        )));
    }
    panels::vertical_scroll(style, content)
        .height(iced::Fill)
        .into()
}
