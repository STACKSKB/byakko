//! Real Iced layout and software-rendered frames with an in-memory Nia87 session.
use super::*;
use byakko_core::{
    contract::{CompletionPayload, FeatureResult},
    model::{lighting as light, macros as sequence, picture as rgb},
    projection::tester::{LayoutSelection, Size as TesterSize, Standard, layout_for},
};
use byakko_devices::nia87::{application, looks::Look};
use iced::{
    Color, Rectangle, Size,
    advanced::{
        Layout, layout, renderer,
        widget::{Id, Operation, Tree},
    },
    mouse,
};
use std::collections::{BTreeMap, HashMap};

fn fixture() -> App {
    let mut session = application::session().unwrap();
    session.connect().unwrap();
    let descriptor = session.descriptor();
    let state = State {
        revision: vec![1],
        bindings: descriptor
            .layers
            .iter()
            .map(|layer| {
                (
                    layer.id.clone(),
                    descriptor
                        .keys
                        .iter()
                        .map(|key| {
                            let action = descriptor
                                .actions
                                .iter()
                                .find(|c| c.label == key.label)
                                .map_or(Action::Disabled, |c| c.action.clone());
                            (key.id.clone(), action)
                        })
                        .collect(),
                )
            })
            .collect(),
    };
    let cmd = session.read().unwrap();
    session.accept(cmd.map(|_| CompletionPayload::Keymap(FeatureResult::Read(Ok(state)))));
    let cmd = session.read_lighting().unwrap();
    let schema = session
        .lighting()
        .unwrap()
        .capabilities()
        .effects
        .iter()
        .find(|e| e.id == "13")
        .unwrap();
    let lighting = light::Snapshot {
        backend_id: "nia87".into(),
        revision: vec![2],
        picture_context: vec![13, 1],
        evidence: light::Evidence::Readback,
        content: light::Content::Editable(light::Setting {
            effect: schema.id.clone(),
            option: Some(schema.options[0].id.clone()),
            brightness: schema.brightness.as_ref().map(|r| *r.start()),
            speed: schema.speed.as_ref().map(|r| *r.start()),
            color: None,
        }),
    };
    session.accept(cmd.map(|_| CompletionPayload::Lighting(FeatureResult::Read(Ok(lighting)))));
    let cmd = session.read_picture().unwrap();
    let colors = session
        .picture()
        .unwrap()
        .capabilities()
        .keys
        .iter()
        .map(|id| (id.clone(), [32, 40, 50]))
        .collect();
    let picture = rgb::Snapshot {
        backend_id: "nia87".into(),
        revision: vec![3],
        context_revision: vec![13, 1],
        evidence: rgb::Evidence::Readback,
        content: rgb::Content::Editable(colors),
    };
    session.accept(cmd.map(|_| CompletionPayload::Picture(FeatureResult::Read(Ok(picture)))));
    let slot = session.macros().unwrap().slot().to_owned();
    let cmd = session.read_macro().unwrap();
    let program = sequence::Program {
        repeat_count: 1,
        events: (0..9)
            .map(|n| sequence::Event {
                action: sequence::Action::Key {
                    usage: 4 + n / 2,
                    pressed: n % 2 == 0,
                },
                delay_ms: 25,
            })
            .collect(),
    };
    let snapshot = sequence::Snapshot {
        backend_id: "nia87".into(),
        slot: slot.clone(),
        revision: vec![4],
        content: sequence::Content::Editable(program),
    };
    session.accept(cmd.map(|_| CompletionPayload::Macro {
        slot,
        result: FeatureResult::Read(Ok(snapshot)),
    }));
    let mut app = App::new(
        session,
        Box::new(|_| panic!("render fixture accessed transport")),
    );
    app.style.theme = appearance::theme(&app.appearance.saved);
    app.notice = "Fixture keyboard".into();
    app.keys.selected = app
        .session
        .descriptor()
        .keys
        .iter()
        .find(|key| key.label == "Caps")
        .map(|key| key.id.clone());
    app
}

#[derive(Default)]
struct Bounds {
    cap_ids: HashMap<Id, String>,
    caps: BTreeMap<String, Rectangle>,
    text: Vec<String>,
    timeline: Option<(Rectangle, Rectangle, f32)>,
    inspector: Option<Rectangle>,
    action_list: Option<Rectangle>,
}
impl Operation for Bounds {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
        visit(self);
    }
    fn container(&mut self, id: Option<&Id>, rect: Rectangle) {
        if id == Some(&Id::new("workspace-inspector")) {
            self.inspector = Some(rect);
        }
        if let Some(key) = id.and_then(|id| self.cap_ids.get(id)) {
            assert!(
                self.caps.insert(key.clone(), rect).is_none(),
                "duplicate key {key}"
            );
        }
    }
    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: iced::Vector,
        _: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        if id == Some(&Id::new("action-catalog")) {
            self.action_list = Some(bounds);
        }
        if id == Some(&Id::new("macro-timeline")) {
            self.timeline = Some((bounds, content, translation.y));
        }
    }
    fn text(&mut self, _: Option<&Id>, _: Rectangle, label: &str) {
        self.text.push(label.to_owned());
    }
}

fn frame(app: &App, width: u32, height: u32, name: &str) -> BTreeMap<String, Rectangle> {
    let size = Size::new(width as f32, height as f32);
    let viewport = Rectangle::with_size(size);
    let mut scene = app.view();
    let mut painter = iced::Renderer::new(iced::Font::DEFAULT, iced::Pixels(14.0));
    let mut tree = Tree::new(&scene);
    let node =
        scene
            .as_widget_mut()
            .layout(&mut tree, &painter, &layout::Limits::new(Size::ZERO, size));
    let layout = Layout::new(&node);
    scene.as_widget_mut().update(
        &mut tree,
        &Event::Window(iced::window::Event::RedrawRequested(Instant::now())),
        layout,
        mouse::Cursor::Unavailable,
        &painter,
        &mut iced::advanced::clipboard::Null,
        &mut iced::advanced::Shell::new(&mut Vec::new()),
        &viewport,
    );
    let (key_ids, expected_count): (Vec<_>, _) = if app.page == Page::Tester {
        let keys = layout_for(app.tester.layout);
        (
            (0..keys.len()).map(|index| index.to_string()).collect(),
            keys.len(),
        )
    } else {
        let ids = app
            .session
            .descriptor()
            .keys
            .iter()
            .filter(|k| k.visible)
            .map(|k| k.id.clone())
            .collect();
        (ids, 87)
    };
    let mut probe = Bounds {
        cap_ids: key_ids
            .into_iter()
            .map(|id| (Id::from(format!("cap-{id}")), id))
            .collect(),
        ..Default::default()
    };
    scene
        .as_widget_mut()
        .operate(&mut tree, layout, &painter, &mut probe);
    assert_eq!(probe.caps.len(), expected_count, "{width}x{height} {name}");
    let inspector = probe.inspector.expect("visible feature inspector");
    if size.width >= app.style.key_sidebar_breakpoint {
        assert!(
            inspector.width >= 511.0,
            "{width}x{height} inspector: {inspector:?}"
        );
    } else {
        assert!(inspector.width >= size.width - 1.0);
        assert!(
            inspector.height >= (size.height - 76.0) * 0.56,
            "{width}x{height} inspector: {inspector:?}"
        );
    }
    if name == "keys" {
        let list = probe.action_list.expect("action list viewport");
        assert!(
            list.width >= 120.0 && list.height >= 40.0,
            "{width}x{height} action list: {list:?}"
        );
    }
    let board_bounds = probe
        .caps
        .values()
        .copied()
        .reduce(|a, b| a.union(&b))
        .unwrap();
    let min_board_width = 225.0;
    assert!(
        board_bounds.width >= min_board_width,
        "{width}x{height} board: {board_bounds:?}"
    );
    for (key, r) in &probe.caps {
        assert!(
            r.width > 0.0
                && r.height > 0.0
                && r.x >= 0.0
                && r.y >= 0.0
                && r.x + r.width <= size.width + 0.1
                && r.y + r.height <= size.height + 0.1,
            "{key} outside {name}: {r:?}"
        );
    }
    assert!(
        !probe
            .text
            .iter()
            .any(|s| s.contains("MDA Lavender") || s.contains("Click Inc OF"))
    );
    if name == "macro-edit"
        && let Some((list, content, _)) = probe.timeline
        && content.height > list.height + 1.0
    {
        scene.as_widget_mut().update(
            &mut tree,
            &Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0.0, y: -5.0 },
            }),
            layout,
            mouse::Cursor::Available(list.center()),
            &painter,
            &mut iced::advanced::clipboard::Null,
            &mut iced::advanced::Shell::new(&mut Vec::new()),
            &viewport,
        );
        let mut scrolled = Bounds {
            cap_ids: probe.cap_ids.clone(),
            ..Default::default()
        };
        scene
            .as_widget_mut()
            .operate(&mut tree, layout, &painter, &mut scrolled);
        assert!(
            scrolled.timeline.unwrap().2 > 0.0,
            "macro timeline should scroll at {width}x{height}"
        );
        assert_eq!(scrolled.caps, probe.caps, "scroll moved the keyboard");
    }
    if let Some(dir) = std::env::var_os("BYAKKO_WORKSPACE_PNG_DIR") {
        scene.as_widget().draw(
            &tree,
            &mut painter,
            &app.style.theme,
            &renderer::Style {
                text_color: Color::BLACK,
            },
            layout,
            mouse::Cursor::Unavailable,
            &viewport,
        );
        let mut pixmap = tiny_skia::Pixmap::new(width, height).unwrap();
        let mut mask = tiny_skia::Mask::new(width, height).unwrap();
        painter.draw(
            &mut pixmap.as_mut(),
            &mut mask,
            &iced_renderer::graphics::Viewport::with_physical_size(Size::new(width, height), 1.0),
            &[viewport],
            Color::WHITE,
        );
        for p in pixmap.data_mut().as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        pixmap
            .save_png(dir.join(format!("{width}x{height}-{name}.png")))
            .unwrap();
    }
    probe.caps
}

#[test]
fn saved_key_preset_stages_only_editable_assignments_for_review() {
    use super::notifications::{click_text, rendered_text};
    let mut app = fixture();
    let path = std::env::temp_dir().join(format!("byakko-keys-{}.json", fastrand::u64(..)));
    let _ = app.update(Message::Keys(keymap::Message::Pane(
        keymap::Pane::TypingPreset,
    )));
    let _ = app.update(Message::Files(files::Message::PresetPath(
        path.display().to_string(),
    )));
    let _ = app.update(Message::Keys(keymap::Message::StagePreset));
    let desired = app.session.keymap().draft().cloned();
    assert!(app.session.keymap().dirty());
    assert!(click_text(&app, "Stage file").is_empty());
    assert!(
        rendered_text(&app)
            .iter()
            .any(|text| text == "Save new preset")
    );
    let result = app.file_job(files::Operation::ExportKeys).unwrap().run();
    let _ = app.update(Message::FileComplete(result));
    assert!(path.exists(), "{}", app.notice);
    let _ = app.update(Message::Revert);
    assert!(matches!(
        click_text(&app, "Stage file").as_slice(),
        [Message::Files(files::Message::Begin(
            files::Operation::ImportKeys
        ))]
    ));
    let result = app.file_job(files::Operation::ImportKeys).unwrap().run();
    let _ = app.update(Message::FileComplete(result));
    std::fs::remove_file(path).unwrap();
    assert_eq!(app.session.keymap().draft(), desired.as_ref());
    assert!(!app.session.busy());
}

#[test]
fn picture_png_round_trip_is_a_local_preview_and_never_overwrites() {
    use super::notifications::rendered_text;
    let mut app = fixture();
    let _ = app.update(Message::Lighting(lighting::Message::Mode(
        lighting::Mode::PerKey,
    )));
    let path = std::env::temp_dir().join(format!("byakko-preview-{}.png", fastrand::u64(..)));
    let _ = app.update(Message::Files(files::Message::PicturePath(
        path.display().to_string(),
    )));
    let _ = app.update(Message::Picture(picture::Message::Preview(Look::Rainbow)));
    let expected = app.picture.display_colors(app.session.picture().unwrap());
    assert!(rendered_text(&app).iter().any(|label| label == "Save PNG"));
    for _ in 0..2 {
        let result = app.file_job(files::Operation::ExportPicture).unwrap().run();
        let _ = app.update(Message::FileComplete(result));
    }
    assert!(!app.notice.starts_with("Saved"));
    let _ = app.update(Message::Picture(picture::Message::RevertPreview));
    let result = app.file_job(files::Operation::ImportPicture).unwrap().run();
    let _ = app.update(Message::FileComplete(result));
    std::fs::remove_file(path).unwrap();
    let editor = app.session.picture().unwrap();
    assert_eq!(app.picture.display_colors(editor), expected);
    assert!(app.picture.has_preview());
    assert!(!editor.dirty());
    assert!(!app.session.busy());
    assert!(
        rendered_text(&app)
            .iter()
            .any(|label| label == "Apply look")
    );
    let _ = app.update(Message::Picture(picture::Message::RevertPreview));
    assert!(!app.picture.has_preview());
}

#[test]
fn follow_links_to_settings_before_capture_when_backlight_is_unknown() {
    use super::notifications::{click_text, rendered_text};
    let mut app = fixture();
    let modes = app
        .session
        .lighting()
        .unwrap()
        .capabilities()
        .host_modes
        .clone();
    assert!(!modes.is_empty());
    for mode in modes {
        let _ = app.update(Message::Lighting(lighting::Message::Mode(
            lighting::Mode::Host(mode.id),
        )));
        assert!(
            rendered_text(&app)
                .iter()
                .any(|line| line == "Read Backlight before host lighting")
        );
        assert!(click_text(&app, "Start").is_empty());
        let messages = click_text(&app, "Open Settings");
        assert!(matches!(
            messages.as_slice(),
            [Message::Page(Page::Settings)]
        ));
        for message in messages {
            let _ = app.update(message);
        }
        assert_eq!(app.page, Page::Settings);
        assert!(!app.session.busy());
    }
}

#[test]
fn reset_key_stages_only_the_selected_base_position() {
    use super::notifications::{click_text, rendered_text};

    let mut app = fixture();
    let mut remap = |slot: &str| {
        let _ = app.update(Message::Keys(keymap::Message::Key(slot.into())));
        let index = app
            .session
            .descriptor()
            .actions
            .iter()
            .position(|choice| choice.action == Action::Key(0x68))
            .unwrap();
        let _ = app.update(Message::Keys(keymap::Message::Assign(index)));
    };
    remap("slot-009");
    remap("slot-004");
    let before = app.session.keymap().baseline().cloned();
    let messages = click_text(&app, "Reset key");
    assert!(matches!(
        messages.as_slice(),
        [Message::Keys(keymap::Message::ResetKey)]
    ));
    for message in messages {
        let _ = app.update(message);
    }
    let draft = app.session.keymap().draft().unwrap();
    assert_eq!(draft["base"]["slot-004"], Action::Key(225));
    assert_eq!(draft["base"]["slot-009"], Action::Key(0x68));
    assert_eq!(app.session.keymap().baseline(), before.as_ref());
    assert!(!app.session.busy());
    assert!(click_text(&app, "Reset key").is_empty());
    let _ = app.update(Message::Keys(keymap::Message::Layer("fn".into())));
    assert!(!rendered_text(&app).iter().any(|s| s == "Reset key"));
    let draft = app.session.keymap().draft().cloned();
    let _ = app.update(Message::Keys(keymap::Message::ResetKey));
    assert_eq!(app.session.keymap().draft(), draft.as_ref());
}

#[test]
fn factory_reset_dialog_can_be_cancelled_and_rejects_a_stale_connection() {
    use super::notifications::{click_text, rendered_text};

    let mut app = fixture();
    let [diagnostics] = click_text(&app, "Diagnostics").try_into().unwrap();
    assert!(matches!(diagnostics, Message::Page(Page::Archive)));
    let _ = app.update(diagnostics);

    let original_connection = app.session.connection().clone();
    let baseline = app.session.keymap().baseline().unwrap().clone();
    let [request] = click_text(&app, "Factory reset").try_into().unwrap();
    assert!(matches!(request, Message::RequestFactoryReset));
    let _ = app.update(request.clone());
    assert_eq!(app.reset_confirmation.as_ref(), Some(&original_connection));
    assert!(!app.session.busy());
    assert_eq!(app.session.keymap().baseline(), Some(&baseline));
    assert!(
        rendered_text(&app)
            .iter()
            .any(|label| label == "Factory reset this Nia87?")
    );
    assert!(
        rendered_text(&app)
            .iter()
            .any(|label| label.contains("temporarily")
                && label.contains("all three lighting layers"))
    );

    let [cancel] = click_text(&app, "Cancel").try_into().unwrap();
    assert!(matches!(cancel, Message::CancelFactoryReset));
    let _ = app.update(cancel);
    assert!(app.reset_confirmation.is_none());
    assert!(!app.session.busy());
    assert_eq!(app.session.connection(), &original_connection);
    assert_eq!(app.session.keymap().baseline(), Some(&baseline));

    let _ = app.update(request);
    let [confirm] = click_text(&app, "Reset keyboard").try_into().unwrap();
    assert!(matches!(confirm, Message::ConfirmFactoryReset));

    // Simulate a new verified connection while the old confirmation is visible.
    let generation = app.session.connect().unwrap();
    let command = app.session.read().unwrap();
    let outcome = app.session.accept(
        command.map(|_| CompletionPayload::Keymap(FeatureResult::Read(Ok(baseline.clone())))),
    );
    assert_eq!(outcome, Outcome::Loaded);
    assert!(
        app.can_reset(),
        "the new connection must otherwise allow reset"
    );

    let _ = app.update(confirm);
    assert!(app.reset_confirmation.is_none());
    assert!(!app.session.busy());
    assert_eq!(
        app.session.connection(),
        &Connection::Connected { generation }
    );
    assert_eq!(app.session.keymap().baseline(), Some(&baseline));
}

#[test]
fn factory_reset_is_unavailable_with_a_draft_and_keeps_the_edit() {
    use super::notifications::click_text;

    let mut app = fixture();
    let _ = app.update(Message::Keys(keymap::Message::StagePreset));
    assert!(app.session.keymap().dirty());
    let draft = app.session.keymap().draft().unwrap().clone();
    let _ = app.update(Message::Page(Page::Archive));
    assert!(click_text(&app, "Factory reset").is_empty());
    let _ = app.update(Message::RequestFactoryReset);
    let _ = app.update(Message::ConfirmFactoryReset);
    assert!(app.reset_confirmation.is_none());
    assert!(!app.session.busy());
    assert_eq!(app.session.keymap().draft(), Some(&draft));
}

#[test]
fn reset_key_stages_verified_fn_defaults_and_rejects_protected_escape() {
    use super::notifications::{click_text, rendered_text};

    let mut app = fixture();
    let mut baseline = app.session.keymap().baseline().unwrap().clone();
    for assignments in baseline.bindings.values_mut() {
        for action in assignments.values_mut() {
            *action = Action::Disabled;
        }
    }
    let mut function = vec![[0; 4]; 128];
    function[0] = [0, 0, 0x29, 0];
    function[12] = [0, 0, 4, 0];
    let fn_bindings = baseline.bindings.get_mut("fn").unwrap();
    fn_bindings.insert("slot-000".into(), Action::Key(0x29));
    fn_bindings.insert("slot-012".into(), Action::Key(4));
    baseline.revision = serde_json::to_vec(&serde_json::json!({
        "format_version": 1,
        "firmware": 0x0100,
        "profile": 0,
        "base": vec![[0; 4]; 128],
        "function": function,
    }))
    .unwrap();
    let command = app.session.read().unwrap();
    let outcome = app.session.accept(
        command.map(|_| CompletionPayload::Keymap(FeatureResult::Read(Ok(baseline.clone())))),
    );
    assert_eq!(outcome, Outcome::Loaded);

    let _ = app.update(Message::Keys(keymap::Message::Layer("fn".into())));
    let _ = app.update(Message::Keys(keymap::Message::Key("slot-012".into())));
    let [reset] = click_text(&app, "Reset key").try_into().unwrap();
    assert!(matches!(reset, Message::Keys(keymap::Message::ResetKey)));
    let _ = app.update(reset);
    let changes = app.session.keymap().changes();
    assert_eq!(
        changes,
        [Change {
            layer: "fn".into(),
            key: "slot-012".into(),
            action: Action::Named {
                id: "nia87:03007000".into(),
            },
        }]
    );
    let draft = app.session.keymap().draft().unwrap().clone();
    assert_eq!(app.session.keymap().baseline(), Some(&baseline));
    assert!(!app.session.busy());

    let _ = app.update(Message::Keys(keymap::Message::Key("slot-000".into())));
    assert!(!rendered_text(&app).iter().any(|text| text == "Reset key"));
    let _ = app.update(Message::Keys(keymap::Message::ResetKey));
    assert_eq!(app.session.keymap().draft(), Some(&draft));
    assert!(!app.session.busy());

    let _ = app.update(Message::Keys(keymap::Message::Pane(
        keymap::Pane::TypingPreset,
    )));
    let _ = app.update(Message::Revert);
    let [stage] = click_text(&app, "Stage Fn defaults").try_into().unwrap();
    let _ = app.update(stage);
    let changes = app.session.keymap().changes();
    assert_eq!(changes.len(), 12);
    assert!(
        changes
            .iter()
            .all(|change| change.layer == "fn" && change.key != "slot-000")
    );
    assert_eq!(app.session.keymap().baseline(), Some(&baseline));
    assert!(!app.session.busy());
}

#[test]
fn nia87_stage_stays_fixed_across_workflows() {
    for (w, h) in [
        (1440, 900),
        (1040, 676),
        (960, 540),
        (850, 500),
        (800, 480),
        (576, 420),
        (800, 600),
        (360, 480),
        (390, 844),
    ] {
        let mut app = fixture();
        let base = frame(&app, w, h, "keys");
        let target = app
            .session
            .descriptor()
            .keys
            .iter()
            .find(|k| k.label == "K")
            .unwrap()
            .id
            .clone();
        let _ = app.update(Message::Keys(keymap::Message::Key(target)));
        let _ = app.update(Message::Keys(keymap::Message::Layer("fn".into())));
        assert_eq!(frame(&app, w, h, "fn-key"), base);
        let output = app
            .session
            .descriptor()
            .actions
            .iter()
            .position(|c| c.action == Action::Key(4))
            .unwrap();
        let _ = app.update(Message::Keys(keymap::Message::Assign(output)));
        assert!(app.session.keymap().dirty());
        assert_eq!(frame(&app, w, h, "pending-key"), base);
        app.session.revert().unwrap();
        app.page = Page::Macros;
        assert_eq!(frame(&app, w, h, "library"), base);
        app.macros.open(macros::Screen::Edit);
        assert_eq!(frame(&app, w, h, "macro-edit"), base);
        app.page = Page::Picture;
        let _ = app.update(Message::Picture(picture::Message::Preview(Look::Esdf)));
        assert!(app.picture.preview_look().is_some());
        assert!(!app.session.picture().unwrap().dirty());
        assert_eq!(frame(&app, w, h, "look-preview"), base);
        let _ = app.update(Message::Picture(picture::Message::RevertPreview));
        assert_eq!(frame(&app, w, h, "look-reverted"), base);
        for (page, name) in [(Page::Settings, "settings"), (Page::Archive, "diagnostics")] {
            app.page = page;
            assert_eq!(frame(&app, w, h, name), base);
        }

        let _ = app.update(Message::Page(Page::Tester));
        let full_size = frame(&app, w, h, "tester");
        let compact = LayoutSelection {
            standard: Standard::Iso,
            size: TesterSize::Sixty,
            ..LayoutSelection::default()
        };
        let _ = app.update(Message::Tester(crate::form::tester::Message::Layout(
            compact,
        )));
        let compact_caps = frame(&app, w, h, "tester-iso-60");
        assert!(compact_caps.len() < full_size.len());
        let compact_keys = layout_for(compact);
        let cap_for_usage = |usage| {
            let index = compact_keys
                .iter()
                .position(|key| key.usage == Some(usage))
                .unwrap();
            compact_caps[&index.to_string()]
        };
        assert!(cap_for_usage(0x28).height > cap_for_usage(0x04).height);

        let _ = app.update(Message::Page(Page::Keys));
        assert_eq!(frame(&app, w, h, "keys-after-tester"), base);
    }
}

mod visual_audit;
