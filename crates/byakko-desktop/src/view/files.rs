//! Local galleries, portable macro documents and local macro names.
use crate::widget::controls::{pick_list, text_input};
use crate::widget::focus_button::button;
use crate::{
    form::files::{Form, GalleryKind, GalleryMessage, GalleryOperation, Message, Operation},
    widget::panels::UiStyle,
};
use byakko_core::editor::{Editor, Status, macros::MacroRules};
use iced::{
    Element, Fill,
    widget::{column, row, text},
};

pub fn gallery<'a>(
    files: &'a Form,
    kind: GalleryKind,
    can_save: bool,
    can_stage: bool,
    idle: bool,
    style: &'a UiStyle,
) -> Element<'a, Message> {
    let form = files.gallery_form(kind);
    let (title, save_label, stage_label) = match kind {
        GalleryKind::Configuration => (
            "Configuration gallery",
            "Save current assignments",
            "Stage assignments",
        ),
        GalleryKind::Lighting => (
            "Lighting gallery",
            "Save displayed colors",
            "Preview saved look",
        ),
    };
    let message = move |intent| Message::Gallery(kind, intent);
    let begin = |operation| Message::Begin(Operation::Gallery(operation));
    let toggle = button(if form.expanded { "Hide gallery" } else { title })
        .on_press_maybe(idle.then_some(message(GalleryMessage::Toggle)));
    if !form.expanded {
        return toggle.into();
    }
    let mut content = column![toggle].spacing(style.spacing.s);
    if !files.gallery_available {
        return content
            .push(text("The per-user Byakko data folder is unavailable."))
            .into();
    }
    if let Some(error) = &files.gallery_error {
        content = content.push(text(error).style(crate::widget::controls::danger));
    }
    let reload = button(if files.gallery.is_some() {
        "Reload gallery"
    } else {
        "Load gallery"
    })
    .on_press_maybe(idle.then_some(begin(GalleryOperation::Load)));
    let Some(catalog) = &files.gallery else {
        return content.push(reload).into();
    };

    let names = catalog.names(kind);
    if names.is_empty() {
        content = content.push(text("No saved items yet."));
    } else {
        content = content.push(
            pick_list(names, form.selected.as_ref(), move |name| {
                message(GalleryMessage::Select(name))
            })
            .placeholder("Choose a saved item")
            .width(Fill),
        );
    }
    if let Some(target) = &form.deleting {
        return content
            .push(text(format!("Delete “{target}” from this gallery?")))
            .push(
                row![
                    button("Delete saved item")
                        .on_press_maybe(idle.then_some(begin(GalleryOperation::Delete(kind)))),
                    button("Cancel")
                        .on_press_maybe(idle.then_some(message(GalleryMessage::CancelDelete))),
                    reload,
                ]
                .spacing(style.spacing.s)
                .wrap(),
            )
            .into();
    }

    let selected = form.selected.as_deref();
    let name = form.name.trim();
    content
        .push(
            row![
                button(stage_label).on_press_maybe(
                    (idle && can_stage && selected.is_some())
                        .then_some(begin(GalleryOperation::Stage(kind)))
                ),
                button("Delete…").on_press_maybe(
                    (idle && selected.is_some()).then_some(message(GalleryMessage::AskDelete))
                ),
                reload,
            ]
            .spacing(style.spacing.s)
            .wrap(),
        )
        .push(
            text_input("Saved item name", &form.name)
                .on_input_maybe(idle.then_some(move |name| message(GalleryMessage::Name(name)))),
        )
        .push(
            row![
                button(save_label).on_press_maybe(
                    (idle && can_save && !name.is_empty())
                        .then_some(begin(GalleryOperation::Save(kind)))
                ),
                button("Rename").on_press_maybe(
                    (idle && selected.is_some_and(|selected| selected != name) && !name.is_empty())
                        .then_some(begin(GalleryOperation::Rename(kind)))
                ),
            ]
            .spacing(style.spacing.s)
            .wrap(),
        )
        .into()
}

pub fn name_controls<'a>(
    form: &'a Form,
    editor: &'a Editor<MacroRules>,
    idle: bool,
    names_available: bool,
    style: &'a UiStyle,
) -> Element<'a, Message> {
    let editable = idle && editor.draft().is_some();
    let mut names = row![
        text("Name"),
        text_input("Macro name", form.name(editor.slot()))
            .on_input_maybe(editable.then_some(Message::Name))
            .width(style.fields.regular)
    ]
    .spacing(style.spacing.s);
    if names_available && form.labels_dirty() {
        names = names.push(button("Save name").on_press_maybe(
            (idle && form.labels_dirty()).then_some(Message::Begin(Operation::SaveLabels)),
        ));
    }
    names.align_y(iced::Alignment::Center).wrap().into()
}

pub fn macros<'a>(
    form: &'a Form,
    editor: &'a Editor<MacroRules>,
    idle: bool,
    _names_available: bool,
    style: &'a UiStyle,
) -> Element<'a, Message> {
    let editable = idle && editor.draft().is_some();
    let toggle = button(if form.expanded {
        "Hide file options"
    } else {
        "Import or export…"
    })
    .on_press_maybe(idle.then_some(Message::Toggle));
    if !form.expanded {
        return toggle.into();
    }
    column![
        toggle,
        text_input("Path to macro JSON", &form.macro_path)
            .on_input_maybe(idle.then_some(Message::MacroPath)),
        row![
            button("Import draft").on_press_maybe(
                (editable && editor.status() == &Status::Ready)
                    .then_some(Message::Begin(Operation::ImportMacro))
            ),
            button("Export new file")
                .on_press_maybe(editable.then_some(Message::Begin(Operation::ExportMacro))),
        ]
        .spacing(style.spacing.s)
        .wrap(),
        text("Import replaces the selected draft. Export creates a new file. Names are local."),
    ]
    .spacing(style.spacing.s)
    .into()
}
