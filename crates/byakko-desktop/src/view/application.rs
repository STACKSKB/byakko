//! The persistent keyboard workspace composes the approved feature layouts.
use crate::widget::focus_button::button;
use crate::{
    controller::discovery::{Availability, Endpoint},
    form::{
        appearance,
        application::{Closing, Message, Page},
        files, host, keymap, lighting, macros, picture, recording, tester,
    },
    view,
    widget::{
        keyboard,
        panels::{self, UiStyle},
    },
};
use byakko_core::{
    editor::Status,
    session::{Connection, Session},
};
use iced::{
    Color, Element, Fill, Length,
    widget::{column, container, responsive, row, scrollable, space, text},
};

#[derive(Clone, PartialEq)]
struct KeyOption {
    id: String,
    label: String,
}

impl std::fmt::Display for KeyOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Clone, Copy)]
pub struct View<'a> {
    pub session: &'a Session,
    pub appearance: &'a appearance::Form,
    pub menu_open: bool,
    pub presence: &'a Availability,
    pub selected_transport: Option<&'a str>,
    pub monitor_transports: bool,
    pub transport_scan_pending: bool,
    pub transport_opening: bool,
    #[cfg(target_os = "linux")]
    pub keyboard_access: Option<(
        crate::form::application::AccessRule,
        &'a crate::form::application::KeyboardAccess,
    )>,
    pub can_choose_transport: bool,
    pub confirm_transport_switch: bool,
    pub confirm_reset: bool,
    pub can_reset: bool,
    pub bluetooth: bool,
    pub keys: &'a keymap::Form,
    pub macros: &'a macros::Form,
    pub lighting: &'a lighting::Form,
    pub host: &'a host::Form,
    pub host_preparing: bool,
    pub audio_active: Option<bool>,
    pub picture: &'a picture::Form,
    pub files: &'a files::Form,
    pub files_busy: bool,
    pub names_available: bool,
    pub tester: &'a tester::Form,
    pub recording_options: &'a recording::Options,
    pub recording_pending: bool,
    pub page: Page,
    pub closing: Closing,
    pub notice: &'a str,
    pub has_unsaved_changes: bool,
    pub style: &'a UiStyle,
}
impl View<'_> {
    fn editing_allowed(&self) -> bool {
        !self.session.blocks_editing()
            && !self.files_busy
            && !self.session.recording()
            && !self.recording_pending
            && !self.host_preparing
            && self.session.host().is_idle()
    }
    fn idle(&self) -> bool {
        !self.session.busy()
            && !self.files_busy
            && !self.session.recording()
            && !self.recording_pending
            && !self.host_preparing
            && self.session.host().is_idle()
    }
}

pub fn view<'a>(input: View<'a>) -> Element<'a, Message> {
    let base: Element<'a, Message> = responsive(move |size| {
        let wide = size.width >= input.style.key_sidebar_breakpoint;
        let brand = text("Byakko").size(22);
        let navigation = scrollable(navigation(input))
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ))
            .width(Fill);
        let awaiting_choice = input.selected_transport.is_none()
            && matches!(input.presence, Availability::Choices(_));
        // A failed write or conflict keeps the draft and suspends automatic
        // refresh. The explicit read still targets only the pinned endpoint.
        let recovery = input.selected_transport.is_some() && input.session.requires_manual_read();
        let reconnect = nav_button(
            text("Read / reconnect").size(14),
            true,
            (input.idle()
                && (!input.has_unsaved_changes || recovery)
                && !input.transport_opening
                && !awaiting_choice)
                .then_some(Message::Read),
        );
        let gear = nav_button(
            text("⚙").size(26),
            input.menu_open,
            input.editing_allowed().then_some(Message::ToggleMenu),
        );
        let header: Element<'a, Message> = if wide {
            row![brand, reconnect, navigation, gear]
                .spacing(if size.width < 1050.0 { 8 } else { 24 })
                .align_y(iced::Alignment::Center)
                .height(Length::Fixed(60.0))
                .padding(iced::Padding::default().left(22).right(22))
                .into()
        } else {
            column![
                row![brand, reconnect, space::horizontal(), gear]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                navigation
            ]
            .height(Length::Fixed(76.0))
            .padding(iced::Padding::default().left(10).right(10))
            .into()
        };
        let mut content = column![container(header).style(|_| container::Style {
            background: Some(iced::Background::Color(Color::BLACK)),
            text_color: Some(Color::WHITE),
            ..Default::default()
        })];
        if input.monitor_transports
            && let Some(controls) = transport_controls(input)
        {
            content = content.push(controls);
        }
        content
            .push(
                responsive(move |available| workspace(input, wide, available))
                    .width(Fill)
                    .height(Fill),
            )
            .height(Fill)
            .into()
    })
    .width(Fill)
    .height(Fill)
    .into();
    let confirm_close = input.closing == Closing::ConfirmDiscard;
    let blocked = input.menu_open
        || input.appearance.open
        || confirm_close
        || input.confirm_transport_switch
        || input.confirm_reset;
    let base = crate::widget::tester_capture::capture(
        base,
        !blocked && input.page == Page::Tester && input.tester.active(),
        Message::Tester(crate::form::tester::Message::Pause),
    );
    let layers = iced::widget::stack![crate::widget::inert::guard(base, blocked)];
    if input.appearance.open && !confirm_close && !input.confirm_transport_switch {
        return layers
            .push(
                container(iced::widget::opaque(
                    view::appearance::view(input.appearance, input.style).map(Message::Appearance),
                ))
                .padding(input.style.spacing.page_padding)
                .center_x(Fill)
                .center_y(Fill),
            )
            .into();
    }
    if input.menu_open && !confirm_close && !input.confirm_transport_switch {
        let backdrop = iced::widget::mouse_area(space::Space::new().width(Fill).height(Fill))
            .on_press(Message::DismissMenu);
        let menu = container(iced::widget::opaque(application_menu(input)))
            .align_right(Fill)
            .padding(iced::Padding::default().top(42).right(10));
        return layers.push(backdrop).push(menu).into();
    }
    let (title, detail, keep, discard, label) = if confirm_close {
        (
            "Discard unsaved changes?",
            "Your unsaved changes will be lost when Byakko closes.",
            Message::KeepEditing,
            Message::Discard,
            "Discard & close",
        )
    } else if input.confirm_reset {
        (
            "Factory reset this Nia87?",
            "This can erase assignments, macros, lighting and settings. Byakko temporarily switches effects to back up all three lighting layers before resetting. Local galleries stay intact. There is no automatic restore. Keep the keyboard connected.",
            Message::CancelFactoryReset,
            Message::ConfirmFactoryReset,
            "Reset keyboard",
        )
    } else if input.confirm_transport_switch {
        (
            "Discard changes and switch connections?",
            "Your unsaved edits for the selected connection will be discarded.",
            Message::CancelTransportSwitch,
            Message::ConfirmTransportSwitch,
            "Discard & switch",
        )
    } else {
        return layers.into();
    };
    let dialog = container(
        column![
            text(title).size(input.style.type_scale.section_title),
            text(detail),
            row![
                button(if input.confirm_reset {
                    "Cancel"
                } else {
                    "Keep editing"
                })
                .on_press(keep),
                button(label).on_press(discard)
            ]
            .spacing(input.style.spacing.m)
            .wrap(),
        ]
        .spacing(input.style.spacing.l),
    )
    .max_width(480)
    .padding(input.style.spacing.panel_padding)
    .style(panels::floating_surface);
    layers
        .push(
            container(iced::widget::opaque(dialog))
                .padding(input.style.spacing.s as u16)
                .center_x(Fill)
                .center_y(Fill),
        )
        .into()
}

fn navigation<'a>(input: View<'a>) -> iced::widget::Row<'a, Message> {
    let mut navigation = row![].spacing(2);
    for (label, page, available) in [
        ("Keys", Page::Keys, true),
        ("Macros", Page::Macros, input.session.macros().is_some()),
        (
            "Lighting",
            Page::Lighting,
            input.session.lighting().is_some() || input.session.picture().is_some(),
        ),
        (
            "Settings",
            Page::Settings,
            input.session.settings().is_some(),
        ),
        (
            "Diagnostics",
            Page::Archive,
            input.session.archive().is_some(),
        ),
        ("Tester", Page::Tester, true),
    ] {
        if available {
            navigation = navigation.push(nav_button(
                text(label).size(14),
                input.page == page || (page == Page::Lighting && input.page == Page::Picture),
                input.editing_allowed().then_some(Message::Page(page)),
            ));
        }
    }
    navigation
}

fn transport_controls(input: View<'_>) -> Option<Element<'_, Message>> {
    let controls = row![].spacing(8).align_y(iced::Alignment::Center);
    let controls = match input.presence {
        Availability::Ready(endpoint)
            if input.selected_transport.is_some_and(|id| id != endpoint.id) =>
        {
            controls.push(transport_control(input, endpoint))
        }
        Availability::Choices(endpoints) => endpoints.iter().fold(controls, |row, endpoint| {
            row.push(transport_control(input, endpoint))
        }),
        _ if input.transport_scan_pending => controls,
        _ => return None,
    };
    let controls = if input.transport_scan_pending {
        controls.push(text("Checking connections…"))
    } else {
        controls
    };
    Some(container(controls.wrap()).padding([4, 10]).into())
}

fn application_menu(input: View<'_>) -> Element<'_, Message> {
    let mut items = column![
        button("Appearance")
            .width(Fill)
            .on_press(Message::Appearance(appearance::Message::Open))
    ]
    .spacing(5);
    if input.monitor_transports {
        items = items.push(
            button("Find connections").width(Fill).on_press_maybe(
                (input.can_choose_transport && !input.transport_scan_pending)
                    .then_some(Message::RefreshTransports),
            ),
        );
    }
    #[cfg(target_os = "linux")]
    if let Some((rule, access)) = input.keyboard_access {
        use crate::form::application::{AccessRule, KeyboardAccess};
        let bluetooth = rule == AccessRule::Bluetooth;
        if *access == KeyboardAccess::Confirm(rule) {
            let (heading, notice, allow) = if bluetooth {
                (
                    "Allow Bluetooth access?",
                    "Linux gives other programs running as your active desktop user access to key and pointer reports from matching Nia87 Bluetooth keyboards. This permission persists after reconnecting.",
                    "Allow Bluetooth access",
                )
            } else {
                (
                    "Allow receiver live updates?",
                    "Linux also gives programs running as your active desktop user access to key and pointer reports on this receiver interface. The permission persists after reconnecting.",
                    "Allow receiver access",
                )
            };
            items = column![
                text(heading).size(17),
                text(notice).size(14),
                button(allow).on_press(Message::EnableKeyboardAccess(rule)),
                button("Cancel").on_press(Message::CancelInputAccess),
            ]
            .spacing(8);
        } else {
            let enabled = !matches!(access, KeyboardAccess::Pending(_)) && input.editing_allowed();
            if !bluetooth {
                items = items.push(button("Set up keyboard access").width(Fill).on_press_maybe(
                    enabled.then_some(Message::EnableKeyboardAccess(AccessRule::Usb)),
                ));
            }
            let label = if bluetooth {
                "Bluetooth access…"
            } else {
                "Receiver live updates…"
            };
            items = items.push(
                button(label)
                    .width(Fill)
                    .on_press_maybe(enabled.then_some(Message::ReviewInputAccess)),
            );
            match access {
                KeyboardAccess::Pending(_) => {
                    items = items.push(text("Waiting for Linux permission setup…").size(13))
                }
                KeyboardAccess::Finished(message) => items = items.push(text(message).size(13)),
                _ => {}
            }
        }
    }
    container(items)
        .padding(10)
        .max_width(300)
        .style(panels::floating_surface)
        .into()
}

fn transport_control<'a>(input: View<'a>, endpoint: &Endpoint) -> Element<'a, Message> {
    if input.selected_transport == Some(endpoint.id.as_str()) {
        text(format!("{} (selected)", endpoint.label)).into()
    } else {
        button(endpoint.label)
            .on_press_maybe(
                (input.can_choose_transport && !input.transport_scan_pending)
                    .then(|| Message::ChooseTransport(endpoint.id.clone())),
            )
            .into()
    }
}

fn nav_button(
    label: iced::widget::Text<'static>,
    active: bool,
    message: Option<Message>,
) -> Element<'static, Message> {
    use iced::widget::button::Status;
    button(label.height(34).align_y(iced::Alignment::Center))
        .padding([0, 12])
        .on_press_maybe(message)
        .style(move |_theme, status| {
            let enabled = status != Status::Disabled;
            let highlighted =
                enabled && (active || matches!(status, Status::Hovered | Status::Pressed));
            iced::widget::button::Style {
                // Contrast is computed against the button surface. The header
                // is black even when the rest of the application uses a light theme.
                background: Some(iced::Background::Color(if highlighted {
                    Color::from_rgb8(55, 55, 60)
                } else {
                    Color::BLACK
                })),
                text_color: if !enabled {
                    Color::from_rgb8(136, 136, 141)
                } else if highlighted {
                    Color::WHITE
                } else {
                    Color::from_rgb8(189, 189, 194)
                },
                border: iced::Border {
                    color: Color::from_rgb8(109, 101, 169),
                    width: if highlighted { 1.0 } else { 0.0 },
                    radius: 5.0.into(),
                },
                ..Default::default()
            }
        })
        .into()
}

fn workspace<'a>(input: View<'a>, wide: bool, size: iced::Size) -> Element<'a, Message> {
    // In stacked layouts the board gives up vertical space first. Keep the
    // inspector scroll areas usable when a short window also has a transport chooser.
    let compact_stage_height = if size.width < 480.0 {
        (size.height * 0.40).clamp(174.0, 237.0)
    } else {
        (size.height * 0.32).clamp(114.0, 237.0)
    };
    let inspector_height = if wide {
        size.height
    } else {
        size.height - compact_stage_height
    };

    let idle = input.idle();
    let detail: Element<'a, Message> = if input.page == Page::Macros {
        macro_workspace(input)
    } else if input.page == Page::Keys {
        let editable = input.editing_allowed()
            && input.session.keymap().status() == &Status::Ready
            && matches!(input.session.connection(), Connection::Connected { .. });
        let assignment = view::keymap::view(
            input.keys,
            input.session,
            input.files,
            editable,
            idle,
            input.style,
        );
        if input.keys.pane == keymap::Pane::Remap {
            let whole_pane_scroll = inspector_height < 340.0;
            let catalog = view::catalog::view(
                &input.keys.catalog,
                &input.session.descriptor().actions,
                input.keys.selected_action(input.session.keymap()),
                editable && input.keys.can_assign(input.session.keymap()),
                idle,
                input.style,
                whole_pane_scroll,
            )
            .map(Message::Keys);
            if whole_pane_scroll {
                panels::vertical_scroll(
                    input.style,
                    column![assignment, catalog].spacing(input.style.spacing.m),
                )
                .id("action-catalog")
                .on_scroll(|_| {
                    Message::Keys(keymap::Message::Catalog(
                        crate::form::catalog::Message::Scrolled,
                    ))
                })
                .height(Fill)
                .into()
            } else {
                column![
                    container(
                        panels::vertical_scroll(input.style, assignment).height(Length::Shrink)
                    )
                    .max_height((inspector_height * 0.3).clamp(64.0, 150.0)),
                    catalog,
                ]
                .height(Fill)
                .into()
            }
        } else {
            panels::vertical_scroll(input.style, assignment)
                .height(Fill)
                .into()
        }
    } else if input.page == Page::Tester {
        view::tester::view(input.tester, input.style).map(Message::Tester)
    } else {
        match input.page {
            Page::Lighting | Page::Picture => lighting_workspace(input),
            Page::Settings => match input.session.settings() {
                Some(editor) => view::settings::view(
                    editor,
                    !input.files_busy
                        && (!input.session.blocks_editing() || editor.submitted().is_some()),
                    idle && matches!(input.session.connection(), Connection::Connected { .. }),
                    input.style,
                )
                .map(Message::Settings),
                None => text("Settings are unavailable for this keyboard.").into(),
            },
            Page::Archive => match input.session.archive() {
                Some(capture) => {
                    let body = view::archive::view(
                        input.files,
                        capture,
                        idle,
                        matches!(input.session.connection(), Connection::Connected { .. }),
                        byakko_devices::nia87::firmware_summary(input.session),
                        input.style,
                    )
                    .map(Message::Files);
                    if input.session.descriptor().backend_id == "nia87" {
                        let explanation = if input.bluetooth {
                            "Connect with USB or 2.4 GHz to reset."
                        } else if input.can_reset {
                            "Saves a backup with all three lighting layers, then resets the keyboard."
                        } else {
                            "Read the keyboard and finish pending edits or previews first."
                        };
                        column![
                            body,
                            row![
                                button("Factory reset").on_press_maybe(
                                    input.can_reset.then_some(Message::RequestFactoryReset)
                                ),
                                text(explanation).size(13)
                            ]
                            .spacing(input.style.spacing.m)
                            .align_y(iced::Alignment::Center)
                        ]
                        .spacing(input.style.spacing.s)
                        .into()
                    } else {
                        body
                    }
                }
                None => text("Diagnostic capture is unavailable for this keyboard.").into(),
            },
            Page::Keys | Page::Macros | Page::Tester => unreachable!("handled workspace"),
        }
    };
    let inspector = container(detail)
        .id("workspace-inspector")
        .padding(if wide { 16 } else { 8 })
        .width(Fill)
        .height(Fill)
        .style(|theme| container::Style {
            background: Some(iced::Background::Color(
                theme.extended_palette().background.weak.color,
            )),
            ..Default::default()
        });
    if wide {
        row![
            container(stage(input, true)).width(Fill).height(Fill),
            inspector.width(Length::Fixed((size.width * 0.44).round().max(512.0))),
        ]
        .height(Fill)
        .into()
    } else {
        column![
            container(stage(input, false)).height(Length::Fixed(compact_stage_height)),
            inspector,
        ]
        .height(Fill)
        .into()
    }
}

fn stage<'a>(input: View<'a>, wide: bool) -> Element<'a, Message> {
    responsive(move |size| {
        let board_title = if input.page == Page::Tester {
            format!(
                "{} {}",
                input.tester.layout.standard, input.tester.layout.size
            )
        } else {
            input.session.descriptor().device_name.clone()
        };
        let portrait = !wide && size.width <= 650.0;
        let spacious = wide && size.width >= 500.0;
        let picker = || -> Element<'a, Message> {
            if !matches!(input.page, Page::Keys | Page::Macros) {
                return text("").into();
            }
            let choices: Vec<KeyOption> = input
                .session
                .descriptor()
                .keys
                .iter()
                .filter(|key| key.visible)
                .map(|key| KeyOption {
                    id: key.id.clone(),
                    label: key.label.clone(),
                })
                .collect();
            let selected = choices
                .iter()
                .find(|choice| Some(&choice.id) == input.keys.selected.as_ref())
                .cloned();
            crate::widget::controls::pick_list(choices, selected, |choice: KeyOption| {
                Message::Keys(keymap::Message::Key(choice.id))
            })
            .width(Length::Fixed(115.0))
            .into()
        };
        let layers: Element<'a, Message> = if matches!(input.page, Page::Keys | Page::Macros) {
            view::keymap::layers(
                input.keys,
                input.session,
                input.editing_allowed(),
                input.style,
            )
            .into()
        } else {
            text("").into()
        };
        if size.width < 480.0 && !wide && size.height < 200.0 {
            let controls = row![
                text(board_title.clone()).size(20),
                space::horizontal(),
                layers,
                picker(),
            ]
            .height(34)
            .align_y(iced::Alignment::Center)
            .spacing(4);
            return column![controls, board(input), container(status(input)).height(20)]
                .padding([2, 6])
                .width(Fill)
                .height(Fill)
                .into();
        }
        if !wide && size.height < 200.0 {
            // On a short window, put controls beside the board. Stacking
            // two control rows above and below it leaves only a sliver for keys.
            let rail = column![
                row![
                    text(board_title.clone()).size(20),
                    space::horizontal(),
                    layers
                ]
                .align_y(iced::Alignment::Center),
                picker(),
                status(input),
            ]
            .spacing(4)
            .padding(4)
            .width(174)
            .height(Fill);
            return row![rail, board(input)].width(Fill).height(Fill).into();
        }
        let mut header = row![
            text(board_title.clone()).size(if spacious { 32 } else { 22 }),
            space::horizontal(),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center);
        if !wide && !portrait {
            header = header.push(picker());
        }
        header = header.push(layers);
        let header = header
            .padding(
                iced::Padding::default()
                    .left(if spacious { 22 } else { 10 })
                    .right(if spacious { 22 } else { 10 }),
            )
            .height(Length::Fixed(if spacious { 68.0 } else { 40.0 }));
        let mut footer = row![status(input)]
            .spacing(8)
            .align_y(iced::Alignment::Center);
        if wide || portrait {
            footer = footer.push(picker());
        }
        let footer = footer
            .padding(
                iced::Padding::default()
                    .left(if spacious { 22 } else { 10 })
                    .right(if spacious { 22 } else { 10 }),
            )
            .height(Length::Fixed(if wide {
                52.0
            } else if portrait {
                47.0
            } else {
                23.0
            }));
        container(column![header, board(input), footer].height(Fill))
            .height(Fill)
            .width(Fill)
            .style(|theme| container::Style {
                background: Some(iced::Background::Color(
                    theme.extended_palette().background.base.color,
                )),
                ..Default::default()
            })
            .into()
    })
    .height(Fill)
    .width(Fill)
    .into()
}

fn board<'a>(input: View<'a>) -> Element<'a, Message> {
    if input.page == Page::Tester {
        let form = input.tester;
        let colors = form
            .keys
            .iter()
            .filter_map(|key| {
                let usage = key.position?;
                let color = if form.test.held().any(|held| held == usage) {
                    [35, 112, 70]
                } else if form.test.tested().contains(&usage) {
                    [36, 79, 123]
                } else {
                    return None;
                };
                Some((key.id.clone(), color))
            })
            .collect();
        let selected = form
            .inspected
            .and_then(|usage| form.keys.iter().find(|key| key.position == Some(usage)))
            .map(|key| key.id.clone());
        return keyboard::colored_view_with_labels(
            input.style,
            form.keys.iter().collect(),
            selected,
            colors,
            Default::default(),
            |key| {
                key.position
                    .map(|usage| Message::Tester(tester::Message::Inspect(usage)))
            },
        );
    }
    let descriptor = input.session.descriptor();
    let labels = keyboard::labels_for_layer(
        descriptor,
        input.session.keymap().draft(),
        if matches!(input.page, Page::Keys | Page::Macros) {
            &input.keys.layer
        } else {
            descriptor
                .layers
                .first()
                .map_or("", |layer| layer.id.as_str())
        },
        |action| {
            input
                .session
                .macros()
                .and_then(|editor| input.files.assignment_name(action, editor.capabilities()))
                .map(str::to_owned)
        },
    );
    if matches!(input.page, Page::Lighting | Page::Picture)
        && lighting_mode(input.session, input.lighting) == Some(lighting::Mode::PerKey)
        && let Some(editor) = input.session.picture()
    {
        return view::picture::board(
            input.picture,
            descriptor,
            editor,
            !input.files_busy
                && (!input.session.blocks_editing() || editor.submitted().is_some())
                && picture_is_displayed(input.session),
            input.style,
            labels,
        )
        .map(Message::Picture);
    }
    keyboard::view_with_labels(
        input.style,
        descriptor.keys.iter().filter(|key| key.visible).collect(),
        matches!(input.page, Page::Keys | Page::Macros)
            .then(|| input.keys.selected.clone())
            .flatten(),
        matches!(input.page, Page::Keys | Page::Macros),
        labels,
        move |key| {
            (input.editing_allowed()
                && matches!(input.page, Page::Keys | Page::Macros)
                && descriptor.key_is_writable(&input.keys.layer, &key.id))
            .then(|| Message::Keys(keymap::Message::Key(key.id.clone())))
        },
    )
}

fn macro_workspace<'a>(input: View<'a>) -> Element<'a, Message> {
    let (Some(editor), Some(library)) = (input.session.macros(), input.session.macro_library())
    else {
        return text("Macros are unavailable for this keyboard.").into();
    };
    let idle = input.idle() && matches!(input.session.connection(), Connection::Connected { .. });
    let bound_slots = editor
        .capabilities()
        .bindings
        .iter()
        .filter(|binding| {
            input.session.keymap().draft().is_some_and(|layers| {
                layers
                    .values()
                    .any(|keys| keys.values().any(|action| action == &binding.action))
            })
        })
        .map(|binding| binding.slot.clone())
        .collect();
    let binding_actions: Vec<_> = editor
        .capabilities()
        .bindings
        .iter()
        .filter(|binding| binding.slot == editor.slot())
        .map(|binding| &binding.action)
        .collect();
    let bound_keys = input
        .session
        .keymap()
        .baseline()
        .map(|snapshot| {
            let binding_actions = &binding_actions;
            snapshot
                .bindings
                .iter()
                .flat_map(|(layer, keys)| {
                    keys.iter().filter_map(move |(key, action)| {
                        if binding_actions.contains(&action) {
                            Some(format!("{layer} · {key}"))
                        } else {
                            None
                        }
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let program = editor.draft();
    let phase = if input.recording_pending {
        view::recording::Phase::Waiting
    } else if input.session.recording() {
        view::recording::Phase::Recording {
            events: program.map_or(0, |program| program.events.len()),
        }
    } else {
        view::recording::Phase::Idle {
            empty: program.is_none_or(|program| program.events.is_empty()),
            editable: idle
                && editor.status() == &Status::Ready
                && program.is_some_and(|program| {
                    editor
                        .capabilities()
                        .editable_repeat_counts
                        .contains(&program.repeat_count)
                }),
        }
    };
    view::macros::view(
        view::macros::View {
            form: input.macros,
            editor,
            descriptor: input.session.descriptor(),
            library,
            names: input.files,
            idle,
            editing_allowed: input.editing_allowed(),
            target: input
                .keys
                .target()
                .filter(|(layer, key)| input.session.descriptor().key_is_writable(layer, key)),
            bound_action: input.keys.selected_action(input.session.keymap()),
            bound_slots,
            bound_keys,
            assignment_ready: input.session.keymap().status() == &Status::Ready
                && !input.session.keymap().dirty(),
            recording: input.session.recording() || input.recording_pending,
            scanning: input.session.catalog_scanning(),
            style: input.style,
        },
        view::recording::controls(input.recording_options, phase, input.style).map(Message::Record),
        program
            .filter(|_| input.session.recording())
            .map(|program| {
                view::recording::preview(
                    program,
                    input.session.descriptor(),
                    editor.capabilities(),
                    input.style,
                )
                .map(Message::Record)
            }),
        view::files::name_controls(
            input.files,
            editor,
            idle,
            input.names_available,
            input.style,
        )
        .map(Message::Files),
        view::files::macros(
            input.files,
            editor,
            idle,
            input.names_available,
            input.style,
        )
        .map(Message::Files),
        Message::Macros,
    )
}

pub(crate) fn lighting_mode(session: &Session, form: &lighting::Form) -> Option<lighting::Mode> {
    if let Some(mode) = &form.mode {
        return Some(mode.clone());
    }
    let effect = &session.lighting()?.draft()?.effect;
    if session
        .picture()
        .and_then(|editor| editor.capabilities().lighting_effect.as_ref())
        == Some(effect)
    {
        Some(lighting::Mode::PerKey)
    } else {
        Some(lighting::Mode::Onboard(effect.clone()))
    }
}

fn lighting_workspace<'a>(input: View<'a>) -> Element<'a, Message> {
    let idle = input.idle() && matches!(input.session.connection(), Connection::Connected { .. });
    let mode = lighting_mode(input.session, input.lighting);
    let editable = !input.files_busy
        && !input.host_preparing
        && input.session.host().is_idle()
        && (!input.session.blocks_editing()
            || input
                .session
                .lighting()
                .is_some_and(|editor| editor.submitted().is_some()));
    let mut controls = column![
        view::lighting::mode_selector(
            input.session.lighting(),
            input.session.picture(),
            mode.clone(),
            editable,
            input.style
        )
        .map(Message::Lighting)
    ]
    .spacing(input.style.spacing.m);
    if matches!(mode, Some(lighting::Mode::PerKey | lighting::Mode::Host(_)))
        && let Some(editor) = input.session.lighting()
        && editor.status() != &Status::Ready
    {
        controls = controls.push(
            view::lighting::view(input.lighting, editor, editable, idle, input.style)
                .map(Message::Lighting),
        );
    }
    let detail = match mode {
        Some(lighting::Mode::PerKey) => input.session.picture().map(|editor| {
            let mut detail = column![].spacing(input.style.spacing.m);
            if let Some(lighting) = input.session.lighting()
                && lighting.draft().is_some_and(|setting| {
                    editor.capabilities().lighting_effect.as_ref() == Some(&setting.effect)
                })
            {
                detail = detail.push(
                    view::lighting::picture_controls(
                        lighting,
                        input.editing_allowed() && !editor.dirty() && editor.submitted().is_none(),
                        input.style,
                    )
                    .map(Message::Lighting),
                );
            }
            detail = detail.push(
                view::picture::view(
                    input.picture,
                    input.session.descriptor(),
                    editor,
                    !input.files_busy
                        && (!input.session.blocks_editing() || editor.submitted().is_some())
                        && picture_is_displayed(input.session),
                    idle,
                    input.style,
                )
                .map(Message::Picture),
            );
            if editor.capabilities().backend_id == "nia87"
                && editor.draft().is_some()
                && editor.status() == &Status::Ready
                && picture_is_displayed(input.session)
            {
                detail = detail.push(
                    view::picture::png_controls(
                        input.files,
                        input.picture.has_preview(),
                        idle,
                        input.style,
                    )
                    .map(Message::Files),
                );
            }
            detail.into()
        }),
        Some(lighting::Mode::Host(_)) => input.session.lighting().map(|editor| {
            let problem = editor
                .capabilities()
                .host_modes
                .iter()
                .find(|mode| Some(&mode.id) == input.host.mode.as_ref())
                .and_then(|mode| {
                    byakko_core::workflow::host::check_setting(mode, input.session.settings()).err()
                });
            let controls = view::host::view(
                input.host,
                editor,
                idle && problem.is_none(),
                input.host_preparing,
                input.session.host().phase(),
                input.audio_active,
                input.style,
            )
            .map(Message::Host);
            if let Some(reason) =
                problem.filter(|_| input.session.host().is_idle() && !input.host_preparing)
            {
                column![
                    text(reason),
                    button("Open Settings").on_press_maybe(
                        input
                            .editing_allowed()
                            .then_some(Message::Page(Page::Settings))
                    ),
                    controls
                ]
                .spacing(input.style.spacing.s)
                .into()
            } else {
                controls
            }
        }),
        _ => input.session.lighting().map(|editor| {
            view::lighting::view(input.lighting, editor, editable, idle, input.style)
                .map(Message::Lighting)
        }),
    };
    if let Some(detail) = detail {
        controls = controls.push(detail);
    }
    panels::vertical_scroll(input.style, controls)
        .height(Fill)
        .into()
}

/// Use the available footer width for a single line. The tooltip preserves
/// the full diagnostic on small windows.
fn status<'a>(input: View<'a>) -> Element<'a, Message> {
    let Some(message) = notice(input) else {
        return space::horizontal().into();
    };
    let line = container(
        text(message.split_whitespace().collect::<Vec<_>>().join(" "))
            .size(14)
            .wrapping(text::Wrapping::None),
    )
    .center_y(Fill)
    .width(Fill)
    .clip(true);
    iced::widget::tooltip(
        line,
        container(text(message).size(14)).max_width(420),
        iced::widget::tooltip::Position::Top,
    )
    .style(container::bordered_box)
    .padding(6)
    .into()
}

pub(crate) fn notice(input: View<'_>) -> Option<String> {
    if input.closing == Closing::Waiting {
        return Some("Waiting for the operation before closing…".into());
    }
    match input.presence {
        Availability::BluetoothNia87 if input.selected_transport.is_none() => {
            return Some("Nia87 detected over Bluetooth. Its configuration interface is unavailable. Try reconnecting, or use USB or the 2.4 GHz receiver.".into());
        }
        Availability::BluetoothKeyboard if input.selected_transport.is_none() => {
            return Some(
                "Bluetooth keyboard detected. No Nia87 configuration connection found.".into(),
            );
        }
        Availability::Missing | Availability::BluetoothKeyboard | Availability::BluetoothNia87 => {
            return Some(if input.selected_transport.is_some() {
                "Keyboard disconnected. Edits kept.".into()
            } else {
                "No keyboard connection found.".into()
            });
        }
        Availability::Ambiguous { count } => {
            return Some(format!(
                "{count} configuration endpoints found. Keep only one Nia87 endpoint per connection type."
            ));
        }
        Availability::Error(_) => {
            return Some("Keyboard discovery failed. Try Read / reconnect.".into());
        }
        Availability::Choices(_) if input.selected_transport.is_none() => {
            return Some("Choose a connection to read the keyboard.".into());
        }
        Availability::Choices(_)
            if input
                .selected_transport
                .is_some_and(|id| !input.presence.contains(id)) =>
        {
            return Some("Selected connection unavailable. Choose a connection to switch.".into());
        }
        Availability::Ready(endpoint)
            if input.selected_transport.is_some_and(|id| id != endpoint.id) =>
        {
            return Some(format!(
                "Selected connection unavailable. Choose {} to switch.",
                endpoint.label
            ));
        }
        Availability::Unknown | Availability::Ready(_) | Availability::Choices(_) => {}
    }
    if input.session.busy() {
        return (!input.notice.is_empty()).then(|| input.notice.into());
    }
    let attention = match input.page {
        Page::Keys => view::status::editor_attention("Keys", input.session.keymap().status()),
        Page::Macros => input
            .session
            .macros()
            .filter(|editor| {
                editor.baseline().is_some()
                    || !matches!(
                        editor.status(),
                        Status::Unverified {
                            problem: byakko_core::contract::Problem::ReadRequired
                        }
                    )
            })
            .and_then(|editor| view::status::editor_attention("Macro", editor.status()))
            .or_else(|| {
                input.session.macro_library().and_then(|library| {
                    library
                        .error()
                        .map(|_| "Macro discovery failed. Retry scan.".into())
                })
            }),
        Page::Lighting | Page::Picture => input
            .session
            .lighting()
            .and_then(|editor| view::status::editor_attention("Lighting", editor.status()))
            .or_else(|| {
                (lighting_mode(input.session, input.lighting) == Some(lighting::Mode::PerKey))
                    .then(|| {
                        input.session.picture().and_then(|editor| {
                            view::status::editor_attention("Colors", editor.status())
                        })
                    })
                    .flatten()
            }),
        Page::Settings => input
            .session
            .settings()
            .and_then(|editor| view::status::editor_attention("Settings", editor.status())),
        Page::Archive | Page::Tester => None,
    };
    attention
        .or_else(|| (!input.notice.is_empty()).then(|| input.notice.into()))
        .or_else(|| view::status::editor_attention("Keys", input.session.keymap().status()))
        .or_else(|| {
            matches!(input.presence, Availability::Unknown)
                .then(|| "Looking for a keyboard…".into())
        })
}

pub(crate) fn picture_is_displayed(session: &Session) -> bool {
    session.picture().is_some_and(|picture| {
        picture
            .capabilities()
            .lighting_effect
            .as_ref()
            .is_none_or(|effect| {
                session.lighting().is_some_and(|lighting| {
                    lighting.status() == &Status::Ready
                        && !lighting.dirty()
                        && lighting
                            .draft()
                            .is_some_and(|setting| setting.effect == *effect)
                })
            })
    })
}
