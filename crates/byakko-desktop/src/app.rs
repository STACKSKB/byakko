//! Window lifecycle and effect delivery. Feature policy stays in core.
#[cfg(target_os = "linux")]
use crate::form::application::{AccessRule, KeyboardAccess};
use crate::{
    config::Config,
    controller::autosave::{Autosave, Feature as AutoFeature},
    controller::connection::{Attach, Connection as Link, RefreshStep},
    controller::discovery::Discovery,
    controller::files::{Accepted as FileAccepted, Files},
    controller::host::{Controller as Host, Outcome as HostOutcome},
    controller::recording::Controller as Recording,
    form::{
        appearance,
        application::{Closing, Message, Page},
        catalog, files, host, keymap, lighting, macros, picture, recording, settings, tester,
    },
    input, view,
    view::status::problem_text,
    widget::panels::UiStyle,
};
use byakko_core::{
    contract::{Command, Completion, CompletionPayload, Problem},
    editor::Status,
    session::{Connection, Outcome, Session},
    workflow::{
        Problem as WorkflowProblem,
        observation::{self, Observation},
    },
};
use iced::{Element, Subscription, Task, window};
use std::{
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};

struct App {
    session: Session,
    appearance: appearance::Form,
    keys: keymap::Form,
    macros: macros::Form,
    recording: Recording,
    tester: tester::Form,
    lighting: lighting::Form,
    host: Host,
    host_form: host::Form,
    picture: picture::Form,
    autosave: Autosave,
    files: Files,
    assignment_binding: Option<(String, String)>,
    new_macro: Option<String>,
    observation: Observation,
    observation_origin: Instant,
    config: Config,
    page: Page,
    link: Link,
    transport_switch: Option<String>,
    reset_confirmation: Option<Connection>,
    #[cfg(target_os = "linux")]
    keyboard_access: crate::form::application::KeyboardAccess,
    closing: Closing,
    menu_open: bool,
    notice: String,
    style: UiStyle,
}

pub fn run(
    session: Session,
    config: Config,
    discovery: Discovery,
    attach: impl Fn(Option<&str>) -> Result<(String, byakko_devices::Executor), String>
    + Send
    + Sync
    + 'static,
) -> iced::Result {
    let mut app = App::new(session, Box::new(attach));
    app.link.monitor(discovery);
    app.files = Files::new(&app.session, config.data_directory.clone());
    app.appearance = appearance::Form::new(config.appearance.clone());
    app.preview_appearance(app.appearance.saved.clone());
    app.config = config;
    let initial = std::cell::RefCell::new(Some(app));
    iced::application(
        move || {
            (
                initial
                    .borrow_mut()
                    .take()
                    .expect("one window owns the session"),
                Task::done(Message::Scan),
            )
        },
        App::update,
        App::view,
    )
    .title("Byakko")
    .theme(|app: &App| app.style.theme.clone())
    .window(window::Settings {
        icon: Some(
            window::icon::from_rgba(
                include_bytes!("../../../packaging/icons/byakko.rgba").to_vec(),
                64,
                64,
            )
            .expect("bundled 64 by 64 RGBA icon"),
        ),
        ..Default::default()
    })
    .window_size(UiStyle::DEFAULT.initial_window)
    .subscription(App::subscription)
    .exit_on_close_request(false)
    .run()
}

impl App {
    fn new(session: Session, attach: Box<Attach>) -> Self {
        Self {
            files: Files::new(&session, None),
            appearance: appearance::Form::new(Ok(None)),
            assignment_binding: None,
            new_macro: None,
            observation: Observation::default(),
            observation_origin: Instant::now(),
            keys: keymap::Form::new(session.descriptor()),
            macros: macros::Form::default(),
            recording: Recording::default(),
            tester: tester::Form::default(),
            lighting: lighting::Form::default(),
            host: Host::default(),
            host_form: host::Form::default(),
            picture: picture::Form::default(),
            autosave: Autosave::default(),
            config: Config::default(),
            page: Page::Keys,
            session,
            link: Link::new(attach),
            transport_switch: None,
            reset_confirmation: None,
            #[cfg(target_os = "linux")]
            keyboard_access: Default::default(),
            closing: Closing::Open,
            menu_open: false,
            notice: String::new(),
            style: UiStyle::DEFAULT,
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let now = match &message {
            Message::Poll(at) => *at,
            _ => Instant::now(),
        };
        let task = self.reduce(message);
        Task::batch([task, self.flush_saves(now, false)])
    }

    fn reduce(&mut self, message: Message) -> Task<Message> {
        #[cfg(target_os = "linux")]
        if let Message::KeyboardAccessFinished(result) = message {
            let KeyboardAccess::Pending(rule) = self.keyboard_access else {
                return Task::none();
            };
            let retry = result.is_ok()
                && self.link.selected_bus().is_none_or(|bus| bus == rule.bus())
                && self.can_choose_transport()
                && self.transport_switch.is_none()
                && !self.has_unsaved_changes()
                && !self.autosave.pending()
                && (self.session.keymap().baseline().is_none() || self.observation.unavailable)
                && (self.link.selected().is_some()
                    || matches!(self.link.presence(), crate::Availability::Ready(_)));
            self.keyboard_access = KeyboardAccess::Finished(
                result.unwrap_or_else(|error| format!("Keyboard access setup: {error}")),
            );
            if retry {
                return self.reduce(Message::Read);
            }
            return Task::none();
        }
        if matches!(message, Message::DismissMenu | Message::Close) {
            self.menu_open = false;
            #[cfg(target_os = "linux")]
            if matches!(self.keyboard_access, KeyboardAccess::Confirm(_)) {
                self.keyboard_access = KeyboardAccess::Idle;
            }
        }
        if let Message::AppearanceSaved(result) = message {
            let failed = result.is_err();
            self.appearance.accept(result);
            if self.closing == Closing::Waiting {
                if failed {
                    self.closing = Closing::Open;
                    return Task::none();
                }
                return self.close();
            }
            return Task::none();
        }
        if let Message::Appearance(message) = message {
            if self.closing != Closing::Open
                || self.transport_switch.is_some()
                || self.session.recording()
                || self.recording.pending()
                || self.host.busy()
                || !self.session.host().is_idle()
            {
                return Task::none();
            }
            if matches!(message, appearance::Message::Open) {
                self.menu_open = false;
                self.tester.pause();
                self.keys.catalog.input = catalog::InputMode::Browse;
            }
            if matches!(message, appearance::Message::Apply) {
                return self.save_appearance();
            }
            if let Some(preferences) = self.appearance.update(message) {
                self.preview_appearance(preferences);
            }
            return Task::none();
        }
        if matches!(&message, Message::Tester(tester::Message::Input(event, _)) if input::tester::pauses(event))
        {
            self.tester.pause();
        }
        if let Message::Tester(
            completion @ (tester::Message::Sources(_) | tester::Message::Usb { .. }),
        ) = message
        {
            self.tester.update(completion);
            return Task::none();
        }
        if let Message::DeviceEvent(event) = message {
            if self.session.connection()
                != &(Connection::Connected {
                    generation: event.generation,
                })
            {
                return Task::none();
            }
            match event.result {
                Ok(change) => {
                    if change == byakko_core::contract::DeviceChange::Configuration {
                        if self.recording.cancel_pending() {
                            self.notice =
                                "Recording cancelled because the keyboard configuration changed. Start recording again."
                                    .into();
                        }
                        self.session.configuration_changed();
                        if let Some(worker) = self.link.executor() {
                            worker.cancel_catalog();
                        }
                    }
                    let now_ms = self.observation_time_ms(Instant::now());
                    self.observation.receive(change, now_ms, &self.session);
                }
                Err(reason) => {
                    self.observation.unavailable = true;
                    self.notice = format!(
                        "Live updates unavailable: {reason}. Use Read / reconnect for a manual refresh."
                    );
                }
            }
            return Task::none();
        }
        if self.closing != Closing::Open
            && !matches!(
                message,
                Message::Poll(_)
                    | Message::Close
                    | Message::Discard
                    | Message::KeepEditing
                    | Message::FileComplete(_)
            )
        {
            return Task::none();
        }
        if self.reset_confirmation.is_some()
            && !matches!(
                message,
                Message::Poll(_)
                    | Message::Close
                    | Message::ConfirmFactoryReset
                    | Message::CancelFactoryReset
            )
        {
            return Task::none();
        }
        if self.transport_switch.is_some()
            && !matches!(
                message,
                Message::Poll(_)
                    | Message::Close
                    | Message::ConfirmTransportSwitch
                    | Message::CancelTransportSwitch
            )
        {
            return Task::none();
        }
        if self.files.busy()
            && !matches!(
                message,
                Message::FileComplete(_) | Message::Poll(_) | Message::Close
            )
        {
            return Task::none();
        }
        if (self.session.recording() || self.recording.pending())
            && !matches!(
                message,
                Message::Record(recording::Message::Stop)
                    | Message::RecordingInput(..)
                    | Message::Close
                    | Message::Poll(_)
            )
        {
            return Task::none();
        }
        if (self.host.busy() || !self.session.host().is_idle())
            && !matches!(
                message,
                Message::Host(
                    host::Message::Stop
                        | host::Message::Displays(_)
                        | host::Message::Parameter(_)
                        | host::Message::Picker
                ) | Message::Poll(_)
                    | Message::Close
            )
        {
            return Task::none();
        }
        match message {
            Message::ToggleMenu => {
                self.menu_open = !self.menu_open;
                self.tester.pause();
                self.keys.catalog.input = catalog::InputMode::Browse;
            }
            Message::DismissMenu => {}
            Message::Appearance(_) | Message::AppearanceSaved(_) => unreachable!(),
            #[cfg(target_os = "linux")]
            Message::ReviewInputAccess => {
                if let Some(rule) = self.input_access_rule()
                    && !matches!(self.keyboard_access, KeyboardAccess::Pending(_))
                {
                    self.keyboard_access = KeyboardAccess::Confirm(rule);
                }
                return Task::none();
            }
            #[cfg(target_os = "linux")]
            Message::CancelInputAccess => {
                if matches!(self.keyboard_access, KeyboardAccess::Confirm(_)) {
                    self.keyboard_access = KeyboardAccess::Idle;
                }
                return Task::none();
            }
            #[cfg(target_os = "linux")]
            Message::EnableKeyboardAccess(rule) => {
                if self
                    .input_access_rule()
                    .is_none_or(|current| current.bus() != rule.bus())
                    || matches!(self.keyboard_access, KeyboardAccess::Pending(_))
                    || (rule != AccessRule::Usb
                        && self.keyboard_access != KeyboardAccess::Confirm(rule))
                {
                    return Task::none();
                }
                self.keyboard_access = KeyboardAccess::Pending(rule);
                let (sender, receiver) = iced::futures::channel::oneshot::channel();
                std::thread::spawn(move || {
                    let _ = sender.send(crate::linux_permissions::enable(rule));
                });
                return Task::perform(
                    async move {
                        receiver
                            .await
                            .unwrap_or_else(|_| Err("The setup worker stopped.".into()))
                    },
                    Message::KeyboardAccessFinished,
                );
            }
            #[cfg(target_os = "linux")]
            Message::KeyboardAccessFinished(_) => unreachable!(),
            Message::Host(message) => return self.update_host(message),
            Message::Files(message) => return self.update_files(message),
            Message::FileComplete(completion) => return self.complete_file(completion),
            Message::Record(message) => {
                let was_recording = self.session.recording();
                let result =
                    self.recording
                        .update(message, &mut self.session, self.link.executor());
                self.recording_notice(result, was_recording);
            }
            Message::RecordingInput(event, at) => {
                let was_recording = self.session.recording();
                let result = self.recording.input(&event, at, &mut self.session);
                self.recording_notice(result, was_recording);
            }
            Message::Tester(message) => {
                if self.page != Page::Tester {
                    return Task::none();
                }
                if matches!(message, tester::Message::Refresh) {
                    self.tester.pause();
                    self.tester.refreshing = true;
                    return Task::perform(
                        async {
                            byakko_devices::tester_input::devices()
                                .map_err(|error| error.to_string())
                        },
                        |result| Message::Tester(tester::Message::Sources(result)),
                    );
                }
                let usb_device = match &message {
                    tester::Message::Source(tester::Source::Device(device)) => Some(device.clone()),
                    _ => None,
                };
                self.tester.update(message);
                if let Some(device) = usb_device {
                    let request = self.tester.usb_request();
                    return Task::perform(
                        async move {
                            let result = byakko_devices::tester_usb::inspect(&device);
                            tester::Message::Usb {
                                request,
                                device,
                                result,
                            }
                        },
                        Message::Tester,
                    );
                }
            }
            Message::Page(page) => {
                self.tester.pause();
                self.keys.catalog.input = catalog::InputMode::Browse;
                self.notice.clear();
                self.page = page;
                if self.session.busy() {
                    return Task::none();
                }
                if page == Page::Picture
                    && self.session.lighting().is_some_and(|editor| editor.dirty())
                {
                    self.autosave.cancel(AutoFeature::Lighting);
                    let request = self.session.save_lighting();
                    return self.submit(request);
                }
                return self.load_page();
            }
            Message::Lighting(message) => return self.update_lighting(message),
            Message::Picture(message) => return self.update_picture(message),
            Message::Settings(message) => return self.update_settings(message),
            Message::Macros(message) => return self.update_macro(message),
            Message::Keys(message) => match self.keys.update(message, &self.session) {
                Ok(Some(keymap::Intent::Edit(change))) => match self.session.edit(change) {
                    Ok(()) => {
                        self.keys.sync_shortcut(self.session.keymap());
                        self.notice.clear();
                    }
                    Err(reason) => self.notice = reason,
                },
                Ok(Some(keymap::Intent::FnDefaults)) => {
                    match byakko_devices::nia87::stage_fn_defaults(&mut self.session) {
                        Ok(()) => {
                            self.keys.sync_shortcut(self.session.keymap());
                            self.notice = if self.session.keymap().dirty() {
                                "Fn defaults staged. Review before saving assignments."
                            } else {
                                "Editable Fn assignments already match the defaults."
                            }
                            .into();
                        }
                        Err(reason) => self.notice = reason,
                    }
                }
                Ok(Some(keymap::Intent::Preset(choice))) => {
                    let preset = match choice {
                        keymap::PresetChoice::Colemak => {
                            byakko_core::editor::keymap_presets::TypingPreset::Colemak
                        }
                        keymap::PresetChoice::Dvorak => {
                            byakko_core::editor::keymap_presets::TypingPreset::Dvorak
                        }
                    };
                    let layer = self.keys.layer.clone();
                    self.notice = self
                        .session
                        .stage_typing_preset(&layer, preset)
                        .err()
                        .unwrap_or_default();
                    if self.notice.is_empty() {
                        self.keys.sync_shortcut(self.session.keymap());
                    }
                }
                Ok(Some(keymap::Intent::Scroll(scroll))) => {
                    let task = match scroll {
                        catalog::Scroll::Top => crate::widget::catalog::top(),
                        catalog::Scroll::Section(category) => {
                            crate::widget::catalog::jump(category)
                        }
                        catalog::Scroll::Measure => crate::widget::catalog::visible(),
                    };
                    return task.map(|message| Message::Keys(keymap::Message::Catalog(message)));
                }
                Ok(None) => {}
                Err(reason) => self.notice = reason,
            },
            Message::Read if !self.session.busy() && !self.link.attaching() => {
                self.keys.catalog.input = catalog::InputMode::Browse;
                self.autosave.clear();
                self.assignment_binding = None;
                self.new_macro = None;
                self.observation = Observation::default();
                self.lighting.mode = None;
                let request = self.link.read(&mut self.session);
                return match request {
                    Ok(Some(command)) => self.submit(Ok(command)),
                    Ok(None) => {
                        self.notice = "Connecting to the keyboard…".into();
                        Task::none()
                    }
                    Err(reason) => self.submit(Err(reason)),
                };
            }
            Message::Save => {
                let request = self.session.save();
                return self.submit(request);
            }
            Message::Revert => {
                self.notice = self.session.revert().err().unwrap_or_default();
                self.keys.sync_shortcut(self.session.keymap());
            }
            Message::Poll(_) => return self.poll(),
            Message::Scan => return self.scan(),
            Message::RefreshTransports if self.can_choose_transport() => {
                self.menu_open = false;
                self.link.request_scan();
                return self.scan();
            }
            Message::ChooseTransport(id) => return self.choose_transport(id),
            Message::ConfirmTransportSwitch => {
                if let Some(id) = self.transport_switch.take()
                    && self.can_choose_transport()
                {
                    return self.switch_transport(&id);
                }
            }
            Message::CancelTransportSwitch => self.transport_switch = None,
            Message::RequestFactoryReset => {
                if self.can_reset() {
                    self.reset_confirmation = Some(self.session.connection().clone());
                }
            }
            Message::CancelFactoryReset => self.reset_confirmation = None,
            Message::ConfirmFactoryReset => {
                if self.reset_confirmation.take().as_ref() == Some(self.session.connection())
                    && self.can_reset()
                {
                    let request = self.session.factory_reset();
                    if request.is_ok()
                        && let Some(worker) = self.link.executor()
                    {
                        worker.cancel_catalog();
                    }
                    return self.submit(request);
                }
            }
            Message::ObserveDevice(at) => return self.observe_device(at),
            Message::DeviceEvent(_) => unreachable!("device events handled before activity guards"),
            Message::Close => return self.close(),
            Message::Discard if self.closing == Closing::ConfirmDiscard => return iced::exit(),
            Message::KeepEditing => self.closing = Closing::Open,
            Message::Read | Message::Discard | Message::RefreshTransports => {}
        }
        Task::none()
    }

    fn recording_notice(&mut self, result: Result<Option<String>, String>, was_recording: bool) {
        match result {
            Ok(Some(notice)) | Err(notice) => self.notice = notice,
            Ok(None) => {}
        }
        if self.session.recording() || self.recording.pending() {
            self.link.invalidate_discovery();
            self.page = Page::Macros;
        } else if was_recording {
            self.macros
                .sync(self.session.macros().and_then(|editor| editor.draft()));
        }
    }

    fn load_page(&mut self) -> Task<Message> {
        if self.session.busy()
            || self.session.recording()
            || self.recording.pending()
            || self.host.busy()
            || self.files.busy()
            || !matches!(self.session.connection(), Connection::Connected { .. })
        {
            return Task::none();
        }
        if self.files.needs_labels() {
            return self.begin_file(files::Operation::LoadLabels);
        }
        if matches!(self.page, Page::Lighting | Page::Picture)
            && view::application::lighting_mode(&self.session, &self.lighting)
                == Some(lighting::Mode::PerKey)
        {
            if self.picture.selected.is_none() {
                self.picture.selected = self.session.picture().and_then(|editor| {
                    self.keys
                        .target()
                        .map(|(_, key)| key)
                        .filter(|key| editor.capabilities().keys.iter().any(|id| id == key))
                        .map(str::to_owned)
                        .or_else(|| editor.capabilities().keys.first().cloned())
                });
            }
            return match self.session.prepare_picture() {
                Ok(Some(command)) => self.submit(Ok(command)),
                Ok(None) => {
                    self.lighting.mode = None;
                    Task::none()
                }
                Err(reason) => {
                    self.notice = reason;
                    Task::none()
                }
            };
        }
        let request = match self.page {
            Page::Lighting if self.session.lighting().is_some_and(needs_read) => {
                Some(self.session.read_lighting())
            }
            Page::Settings if self.session.settings().is_some_and(needs_read) => {
                Some(self.session.read_settings())
            }
            _ => None,
        };
        request.map_or_else(Task::none, |request| self.submit(request))
    }

    fn flush_saves(&mut self, now: Instant, flush: bool) -> Task<Message> {
        if self.session.busy()
            || self.host.busy()
            || self.files.busy()
            || self.session.recording()
            || self.recording.pending()
            || self.closing == Closing::ConfirmDiscard
            || self.transport_switch.is_some()
        {
            return Task::none();
        }
        if !flush && (self.lighting.dragging() || self.picture.dragging()) {
            return Task::none();
        }
        while let Some(feature) = self.autosave.take_due(now, flush) {
            let dirty = match feature {
                AutoFeature::Lighting => {
                    self.session.lighting().is_some_and(|editor| editor.dirty())
                }
                AutoFeature::Picture => self.session.picture().is_some_and(|editor| editor.dirty()),
                AutoFeature::Settings => {
                    self.session.settings().is_some_and(|editor| editor.dirty())
                }
            };
            if !dirty {
                continue;
            }
            let request = match feature {
                AutoFeature::Lighting => self.session.save_lighting(),
                AutoFeature::Picture => {
                    let request = self.session.save_picture();
                    if request.is_ok() {
                        self.picture.paint_submitted();
                    }
                    request
                }
                AutoFeature::Settings => self.session.save_settings(),
            };
            if request.is_err() {
                self.closing = Closing::Open;
            }
            return self.submit(request);
        }
        if self.closing == Closing::Waiting && !self.autosave.pending() {
            self.close()
        } else {
            Task::none()
        }
    }

    fn edited(&mut self, feature: AutoFeature, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.autosave.edited(feature, Instant::now(), &self.config);
                self.notice = "Changes queued for automatic apply.".into();
            }
            Err(reason) => self.notice = reason,
        }
    }

    fn update_files(&mut self, message: files::Message) -> Task<Message> {
        if self.session.blocks_editing()
            || (self.session.busy()
                && matches!(message, files::Message::Begin(_) | files::Message::Capture))
        {
            return Task::none();
        }
        match message {
            files::Message::Gallery(kind, message) => {
                if let Some(operation) = self.files.gallery_message(kind, message) {
                    return self.begin_file(operation);
                }
            }
            files::Message::MacroPath(path) => self.files.form.macro_path = path,
            files::Message::PicturePath(path) => self.files.form.picture_path = path,
            files::Message::PresetPath(path) => self.files.form.preset_path = path,
            files::Message::ArchivePath(path) => self.files.form.archive_path = path,
            files::Message::Name(name) => {
                if let Some(editor) = self.session.macros() {
                    self.files.form.rename(editor.slot(), name);
                }
            }
            files::Message::Toggle => self.files.form.expanded = !self.files.form.expanded,
            files::Message::Begin(operation) => return self.begin_file(operation),
            files::Message::Capture => {
                let request = self.session.capture_archive();
                return self.submit(request);
            }
        }
        Task::none()
    }

    fn file_job(
        &mut self,
        operation: files::Operation,
    ) -> Result<crate::controller::files::Job, String> {
        self.files
            .begin(operation, &self.session, &self.picture, || {
                crate::controller::diagnostics::report(
                    &self.session,
                    &self.link,
                    self.host.last_run(),
                )
            })
    }

    fn begin_file(&mut self, operation: files::Operation) -> Task<Message> {
        match self.file_job(operation) {
            Ok(job) => {
                self.keys.catalog.input = catalog::InputMode::Browse;
                self.link.invalidate_discovery();
                self.notice.clear();
                job.task().map(Message::FileComplete)
            }
            Err(reason) => {
                self.notice = reason;
                Task::none()
            }
        }
    }

    fn complete_file(&mut self, completion: crate::controller::files::Completion) -> Task<Message> {
        match self.files.accept(completion, &mut self.session) {
            None => return Task::none(),
            Some(Err(reason)) => {
                self.closing = Closing::Open;
                self.notice = reason;
                return Task::none();
            }
            Some(Ok(FileAccepted::GalleryPicture(look))) => {
                let result = self
                    .session
                    .picture()
                    .filter(|_| view::application::picture_is_displayed(&self.session))
                    .ok_or("Load the selected layer and try again.".to_owned())
                    .and_then(|editor| self.picture.preview_saved_look(look, editor));
                self.notice = result.err().unwrap_or_else(|| {
                    "Preview ready. Apply look to send it to the keyboard.".into()
                });
            }
            Some(Ok(FileAccepted::Picture(colors))) => {
                let result = self
                    .session
                    .picture()
                    .filter(|_| view::application::picture_is_displayed(&self.session))
                    .ok_or("Load the selected layer and try again.".to_owned())
                    .and_then(|editor| self.picture.preview_frame(None, colors, editor));
                self.notice = result.err().unwrap_or_else(|| {
                    "PNG preview ready. Apply look to send it to the keyboard.".into()
                });
            }
            Some(Ok(FileAccepted::Imported(notice))) => {
                self.notice = notice;
                self.macros
                    .sync(self.session.macros().and_then(|editor| editor.draft()));
            }
            Some(Ok(FileAccepted::Finished(notice))) => self.notice = notice,
        }
        if self.closing == Closing::Waiting {
            self.close()
        } else {
            Task::none()
        }
    }

    fn update_lighting(&mut self, message: lighting::Message) -> Task<Message> {
        if let lighting::Message::Mode(mode) = message {
            match mode {
                lighting::Mode::PerKey => {
                    self.lighting.mode = Some(lighting::Mode::PerKey);
                    return self.reduce(Message::Page(Page::Picture));
                }
                lighting::Mode::Onboard(effect) => {
                    let result = self
                        .session
                        .edit_lighting(byakko_core::model::lighting::Edit::Effect(effect.clone()));
                    if result.is_ok() {
                        self.lighting.mode = None;
                        self.page = Page::Lighting;
                    }
                    self.edited(AutoFeature::Lighting, result);
                }
                lighting::Mode::Host(id) => {
                    let result = self
                        .session
                        .lighting()
                        .ok_or("Lighting is unavailable".to_owned())
                        .and_then(|editor| {
                            self.host_form
                                .update(host::Message::Mode(id.clone()), editor.capabilities())
                        });
                    if result.is_ok() {
                        self.lighting.mode = Some(lighting::Mode::Host(id));
                        self.page = Page::Lighting;
                    }
                    self.notice = result.err().unwrap_or_default();
                }
            }
            return Task::none();
        }
        let request = match message {
            lighting::Message::Read => {
                self.autosave.cancel(AutoFeature::Lighting);
                self.lighting.mode = None;
                self.session.read_lighting()
            }
            lighting::Message::Revert => {
                self.notice = self.session.revert_lighting().err().unwrap_or_default();
                if self.notice.is_empty() {
                    self.autosave.cancel(AutoFeature::Lighting);
                }
                return Task::none();
            }
            message => {
                if let Some(edit) = self.lighting.update(message) {
                    let result = self.session.edit_lighting(edit);
                    self.edited(AutoFeature::Lighting, result);
                }
                return Task::none();
            }
        };
        self.submit(request)
    }

    fn update_picture(&mut self, message: picture::Message) -> Task<Message> {
        let request = match message {
            picture::Message::Preview(look) => {
                let result = self
                    .session
                    .picture()
                    .ok_or("Colors are unavailable".to_owned())
                    .and_then(|editor| self.picture.start_preview(look, editor));
                self.notice = result.err().unwrap_or_default();
                return Task::none();
            }
            picture::Message::ReplacePainted(replace) => {
                self.picture.set_replace_painted(replace);
                return Task::none();
            }
            picture::Message::RevertPreview => {
                if let Some(before) = self.picture.failed_look_before()
                    && let Err(reason) = self.restore_picture_draft(&before)
                {
                    self.notice = reason;
                    return Task::none();
                }
                self.picture.revert_preview();
                self.notice.clear();
                return Task::none();
            }
            picture::Message::ApplyPreview => {
                if !matches!(self.session.connection(), Connection::Connected { .. }) {
                    self.notice = "Connect before applying a look".into();
                    return Task::none();
                }
                if self.session.busy() {
                    self.notice = "Wait for the current device operation".into();
                    return Task::none();
                }
                let target = self
                    .session
                    .picture()
                    .ok_or("Colors are unavailable".to_owned())
                    .and_then(|editor| self.picture.target(editor));
                let target = match target {
                    Ok(target) => target,
                    Err(reason) => {
                        self.notice = reason;
                        return Task::none();
                    }
                };
                let before = self
                    .picture
                    .pre_preview_draft()
                    .expect("preview target has a before-image");
                if let Err(reason) = self.session.stage_picture_snapshot(&target) {
                    self.notice = reason;
                    return Task::none();
                }
                self.autosave.cancel(AutoFeature::Picture);
                let request = self.session.save_picture();
                if let Err(reason) = &request {
                    self.notice = match self.restore_picture_draft(&before) {
                        Ok(()) => reason.clone(),
                        Err(restore) => {
                            format!("{reason}; could not restore original paint: {restore}")
                        }
                    };
                    return Task::none();
                }
                self.picture.look_submitted();
                return self.submit(request);
            }
            picture::Message::Read => {
                self.autosave.cancel(AutoFeature::Picture);
                self.session.read_picture()
            }
            picture::Message::Revert => {
                self.notice = self.session.revert_picture().err().unwrap_or_default();
                if self.notice.is_empty() {
                    self.autosave.cancel(AutoFeature::Picture);
                    self.picture.revert_edits();
                }
                return Task::none();
            }
            message => {
                if let Some(edit) = self
                    .session
                    .picture()
                    .and_then(|editor| self.picture.update(message, editor))
                {
                    let key = match &edit {
                        byakko_core::model::picture::Edit::Color { key, .. }
                        | byakko_core::model::picture::Edit::Channel { key, .. } => key.clone(),
                    };
                    let result = self.session.edit_picture(edit);
                    if result.is_ok() {
                        self.picture
                            .accepted(&key, self.session.picture().expect("accepted picture edit"));
                    }
                    self.edited(AutoFeature::Picture, result);
                }
                return Task::none();
            }
        };
        self.submit(request)
    }

    fn restore_picture_draft(
        &mut self,
        before: &byakko_core::model::picture::Snapshot,
    ) -> Result<(), String> {
        self.session.stage_picture_snapshot(before)?;
        if self.session.picture().is_some_and(|editor| editor.dirty()) {
            self.autosave
                .edited(AutoFeature::Picture, Instant::now(), &self.config);
        }
        Ok(())
    }

    fn update_settings(&mut self, message: settings::Message) -> Task<Message> {
        match message {
            settings::Message::Read => {
                self.autosave.cancel(AutoFeature::Settings);
                let request = self.session.read_settings();
                self.submit(request)
            }
            settings::Message::Revert => {
                if let Err(reason) = self.session.revert_settings() {
                    self.notice = reason;
                } else {
                    self.autosave.cancel(AutoFeature::Settings);
                }
                Task::none()
            }
            settings::Message::Edit(edit) => {
                let result = self.session.edit_settings(edit);
                self.edited(AutoFeature::Settings, result);
                Task::none()
            }
        }
    }
    fn host_notice(&mut self, outcome: HostOutcome) {
        match outcome {
            HostOutcome::None => {}
            HostOutcome::Notice(notice) => self.notice = notice,
            HostOutcome::Finished => {
                self.notice = "Onboard lighting restored and read back.".into()
            }
            HostOutcome::Failed(reason) => {
                self.notice = reason;
                self.closing = Closing::Open;
            }
        }
    }

    fn update_host(&mut self, message: host::Message) -> Task<Message> {
        match message {
            host::Message::Start => {
                if self.autosave.pending() || self.recording.pending() {
                    self.notice = "Finish the current edits before starting host lighting.".into();
                    return Task::none();
                }
                let result = self
                    .link
                    .executor()
                    .ok_or("Read the keyboard before starting host lighting".to_owned())
                    .and_then(|worker| {
                        self.host.start(
                            &self.host_form,
                            &mut self.session,
                            worker,
                            self.link.selected_label(),
                        )
                    });
                match result {
                    Ok(()) => {
                        self.keys.catalog.input = catalog::InputMode::Browse;
                        self.link.invalidate_discovery();
                        self.page = Page::Lighting;
                        self.notice = "Preparing host source…".into();
                    }
                    Err(reason) => self.notice = reason,
                }
            }
            host::Message::Stop => {
                let outcome = self
                    .host
                    .stop(&mut self.session, self.link.executor(), None);
                self.host_notice(outcome);
            }
            host::Message::RefreshDisplays => {
                if matches!(self.host_form.displays, host::Displays::Loading) {
                    return Task::none();
                }
                self.host_form.displays = host::Displays::Loading;
                let (sender, receiver) = iced::futures::channel::oneshot::channel();
                if let Err(error) = std::thread::Builder::new()
                    .name("byakko-displays".into())
                    .spawn(move || {
                        let _ = sender.send(byakko_devices::screen_sample::displays());
                    })
                {
                    self.host_form.displays = host::Displays::Failed(error.to_string());
                    return Task::none();
                }
                return Task::perform(
                    async move {
                        receiver
                            .await
                            .unwrap_or_else(|_| Err("Display discovery stopped".into()))
                    },
                    |result| Message::Host(host::Message::Displays(result)),
                );
            }
            message => {
                if let Some(editor) = self.session.lighting() {
                    let update = matches!(message, host::Message::Parameter(_));
                    let result = self
                        .host_form
                        .update(message, editor.capabilities())
                        .and_then(|()| {
                            if update && self.session.host().active() {
                                self.host.update_parameters(
                                    &self.host_form,
                                    &self.session,
                                    self.link.executor().ok_or("Keyboard disconnected")?,
                                )
                            } else {
                                Ok(())
                            }
                        });
                    self.notice = result.err().unwrap_or_default();
                }
            }
        }
        Task::none()
    }

    fn update_macro(&mut self, message: macros::Message) -> Task<Message> {
        use macros::Message;
        let request = match message {
            Message::Back => {
                if self.session.recording() || self.recording.pending() {
                    self.notice = "Stop recording before leaving this macro.".into();
                } else {
                    self.macros.open(macros::Screen::Library);
                }
                return Task::none();
            }
            Message::Select(slot)
                if self.session.macros().is_some_and(|editor| {
                    editor.slot() == slot && editor.status() == &Status::Ready
                }) =>
            {
                self.macros.open(macros::Screen::Edit);
                return Task::none();
            }
            Message::Select(slot) => {
                let request = self.session.select_macro(&slot).and_then(|()| {
                    self.new_macro = None;
                    self.session.read_macro()
                });
                if request.is_ok() {
                    self.macros.open(macros::Screen::Edit);
                }
                request
            }
            Message::AssignExisting(slot)
                if self.session.macros().is_some_and(|editor| {
                    editor.slot() == slot && editor.status() == &Status::Ready
                }) =>
            {
                self.macros.open(macros::Screen::Assign);
                return Task::none();
            }
            Message::AssignExisting(slot) => {
                let request = self.session.select_macro(&slot).and_then(|()| {
                    self.new_macro = None;
                    self.session.read_macro()
                });
                if request.is_ok() {
                    self.macros.open(macros::Screen::Assign);
                }
                request
            }
            Message::Add => self.session.macro_candidate().and_then(|slot| {
                self.session.select_macro(&slot)?;
                let command = self.session.read_macro()?;
                self.new_macro = Some(slot);
                self.macros.open(macros::Screen::Edit);
                Ok(command)
            }),
            Message::Read => self.session.read_macro(),
            Message::ReadCatalog => self.session.request_macro_catalog(),
            Message::Save => self
                .session
                .macros()
                .ok_or_else(|| "Macros are not available".to_owned())
                .and_then(|editor| {
                    if editor
                        .draft()
                        .is_some_and(|program| !program.events.is_empty())
                    {
                        Ok(editor)
                    } else {
                        Err("Add or record an event before saving.".into())
                    }
                })
                .and_then(|editor| self.macros.validate_repeat(editor))
                .and_then(|()| self.session.save_macro()),
            Message::Assign(binding) => match self.keys.target() {
                Some((layer, key)) => {
                    let request = self
                        .session
                        .macros()
                        .ok_or_else(|| "Macros are not available".to_owned())
                        .and_then(|editor| self.macros.validate_repeat(editor))
                        .and_then(|()| self.session.save_and_assign_macro(layer, key, &binding));
                    if request.is_ok()
                        && let Some(editor) = self.session.macros()
                    {
                        self.assignment_binding = Some((editor.slot().to_owned(), binding));
                    }
                    request
                }
                None => Err("Select a key before assigning a macro".into()),
            },
            Message::Revert => {
                match self.session.revert_macro() {
                    Ok(()) => {
                        self.macros
                            .sync(self.session.macros().and_then(|editor| editor.draft()));
                        if self.session.macros().is_some_and(|editor| {
                            editor.baseline().is_some_and(|snapshot| {
                                matches!(&snapshot.content,
                                    byakko_core::model::macros::Content::Editable(program)
                                        if program.events.is_empty())
                            })
                        }) {
                            self.macros.open(macros::Screen::Library);
                        }
                        self.notice.clear();
                    }
                    Err(reason) => self.notice = reason,
                }
                return Task::none();
            }
            message => {
                if self.session.blocks_editing() {
                    return Task::none();
                }
                let reveal_composer = matches!(message, Message::Event(_) | Message::NewEvent);
                let edit = self
                    .session
                    .macros()
                    .ok_or_else(|| "Macros are not available".to_owned())
                    .and_then(|editor| self.macros.update(message, editor));
                match edit {
                    Ok(Some(edit)) => {
                        let result = self.session.edit_macro(edit.clone());
                        if result.is_ok() {
                            self.macros.accepted(&edit);
                        }
                        self.notice = result.err().unwrap_or_default();
                    }
                    Ok(None) => {
                        self.notice.clear();
                        if reveal_composer {
                            return iced::widget::operation::scroll_to(
                                "macro-timeline",
                                iced::widget::operation::AbsoluteOffset { x: 0.0, y: 0.0 },
                            );
                        }
                    }
                    Err(reason) => self.notice = reason,
                }
                return Task::none();
            }
        };
        self.submit(request)
    }

    fn scan(&mut self) -> Task<Message> {
        if self.host.busy()
            || self.session.busy()
            || self.session.catalog_scanning()
            || self.autosave.pending()
        {
            return Task::none();
        }
        let attaching = self.link.attaching();
        let connection = self.session.connection().clone();
        let request = self.link.scan(&mut self.session);
        if &connection != self.session.connection() {
            self.observation = Observation::default();
        }
        if !matches!(self.session.connection(), Connection::Connected { .. }) {
            self.keys.catalog.input = catalog::InputMode::Browse;
        }
        match request {
            Ok(Some(command)) => self.submit(Ok(command)),
            Ok(None) => {
                if !attaching && self.link.attaching() {
                    self.notice = "Connecting to the keyboard…".into();
                }
                Task::none()
            }
            Err(reason) => {
                self.notice = reason;
                Task::none()
            }
        }
    }

    fn can_choose_transport(&self) -> bool {
        self.closing == Closing::Open
            && !self.appearance.open
            && !self.session.busy()
            && !self.session.catalog_scanning()
            && !self.session.recording()
            && !self.recording.pending()
            && !self.files.busy()
            && !self.host.busy()
            && self.session.host().is_idle()
            && !self.link.settling()
    }

    fn choose_transport(&mut self, id: String) -> Task<Message> {
        if !self.can_choose_transport()
            || self.link.scan_requested()
            || self.link.selected() == Some(id.as_str())
            || !self.link.presence().contains(&id)
        {
            return Task::none();
        }
        self.tester.pause();
        self.keys.catalog.input = catalog::InputMode::Browse;
        if self.has_unsaved_changes()
            || self.autosave.pending()
            || self.macros.composer != macros::Composer::Closed
            || self.picture.has_preview()
        {
            self.transport_switch = Some(id);
            return Task::none();
        }
        self.switch_transport(&id)
    }

    fn switch_transport(&mut self, id: &str) -> Task<Message> {
        let previous = self.link.selected().map(str::to_owned);
        let request = self.link.choose(&mut self.session, id);
        if self.link.selected() != previous.as_deref() {
            self.keys = keymap::Form::new(self.session.descriptor());
            self.macros = macros::Form::default();
            self.lighting = lighting::Form::default();
            self.picture = picture::Form::default();
            self.host_form = host::Form::default();
            self.files.form.bindings.clear();
            self.assignment_binding = None;
            self.new_macro = None;
            self.observation = Observation::default();
            self.autosave.clear();
        }
        match request {
            Ok(Some(command)) => self.submit(Ok(command)),
            Ok(None) => {
                self.notice = "Switching connections…".into();
                Task::none()
            }
            Err(reason) => self.submit(Err(reason)),
        }
    }

    fn submit(&mut self, request: Result<Command, String>) -> Task<Message> {
        let command = match request {
            Ok(command) => command,
            Err(reason) => {
                self.notice = reason;
                return Task::none();
            }
        };
        self.notice = if matches!(
            command.payload,
            byakko_core::contract::CommandPayload::FactoryReset
        ) {
            "Backing up all three lighting layers before reset. Keep the keyboard connected.".into()
        } else {
            String::new()
        };
        self.keys.catalog.input = catalog::InputMode::Browse;
        self.link.invalidate_discovery();
        self.deliver(command)
    }

    fn deliver(&mut self, command: Command) -> Task<Message> {
        match self.link.executor() {
            Some(worker) => {
                if let Err(completion) = worker.try_submit(command) {
                    return self.complete(*completion);
                }
            }
            None => {
                self.picture.save_failed();
                self.notice = self
                    .session
                    .disconnect()
                    .err()
                    .unwrap_or_else(|| "Read the keyboard before editing.".into());
            }
        }
        Task::none()
    }

    /// Onboard changes are observed through the same loaded feature editors.
    fn observation_time_ms(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.observation_origin)
            .as_millis()
            .min(u64::MAX as u128) as u64
    }

    fn can_reset(&self) -> bool {
        self.page == Page::Archive
            && self.closing == Closing::Open
            && self.link.selected_bus() != Some(byakko_devices::hid::Bus::Bluetooth)
            && !self.link.settling()
            && !self.recording.pending()
            && !self.host.busy()
            && !self.files.busy()
            && !self.picture.has_preview()
            && self.macros.composer == macros::Composer::Closed
            && !self.autosave.pending()
            && self.session.check_factory_reset().is_ok()
    }

    fn can_observe(&self) -> bool {
        if self.reset_confirmation.is_some() {
            return false;
        }
        self.closing == Closing::Open
            && self.transport_switch.is_none()
            && !self.recording.pending()
            && !self.host.busy()
            && !self.files.busy()
            && !self.autosave.pending()
            && !self.lighting.dragging()
            && !self.picture.dragging()
            && self.keys.catalog.input != catalog::InputMode::Capture
            && observation::can_observe(&self.session)
    }

    fn observe_device(&mut self, at: Instant) -> Task<Message> {
        let now_ms = self.observation_time_ms(at);
        if !self.can_observe() || !self.observation.ready(now_ms) {
            return Task::none();
        }
        self.continue_observation()
    }

    fn continue_observation(&mut self) -> Task<Message> {
        if self.closing == Closing::Waiting {
            self.observation = Observation::default();
            return self.close();
        }
        if !self.can_observe() {
            return Task::none();
        }
        let now_ms = self.observation_time_ms(Instant::now());
        if !self.observation.ready(now_ms) {
            return Task::none();
        }
        match self.observation.next(&mut self.session) {
            Ok(Some(command)) => self.deliver(command),
            Ok(None) => self.load_page(),
            Err(reason) => {
                self.observation = Observation::default();
                self.notice = reason;
                Task::none()
            }
        }
    }

    fn poll(&mut self) -> Task<Message> {
        if self.session.recording() {
            return Task::none();
        }
        match self.link.poll(&mut self.session) {
            Ok(Some(command)) => {
                self.observation = Observation::default();
                return self.submit(Ok(command));
            }
            Err(reason) => {
                self.notice = reason;
                if self.closing == Closing::Waiting {
                    return self.close();
                }
                return Task::none();
            }
            Ok(None) => {}
        }
        let outcome = self.host.poll(&mut self.session, self.link.executor());
        let finished = matches!(outcome, HostOutcome::Finished);
        self.host_notice(outcome);
        if finished && self.closing == Closing::Waiting {
            return self.close();
        }
        let Some(worker) = self.link.executor() else {
            if self.closing == Closing::Waiting && !self.link.settling() {
                return self.close();
            }
            return Task::none();
        };
        match worker.try_receive() {
            Ok(completion) => self.complete(completion),
            Err(TryRecvError::Empty) => Task::none(),
            Err(TryRecvError::Disconnected) => {
                self.keys.catalog.input = catalog::InputMode::Browse;
                self.autosave.clear();
                self.picture.save_failed();
                self.assignment_binding = None;
                if self.recording.pending() {
                    let _ = self.recording.finish(&mut self.session, Instant::now());
                }
                let failure = self.link.lost(&mut self.session).err();
                self.closing = Closing::Open;
                self.notice = failure.unwrap_or_else(|| {
                    "Connection lost. Edits are retained; reconnect and read before saving.".into()
                });
                Task::none()
            }
        }
    }

    fn complete(&mut self, completion: Completion) -> Task<Message> {
        // Compare only around an explicit read; the editor remains the program owner.
        let macro_before = match &completion.payload {
            CompletionPayload::Macro {
                result: byakko_core::contract::FeatureResult::Read(_),
                ..
            } => self
                .session
                .macros()
                .and_then(|editor| editor.draft())
                .cloned(),
            _ => None,
        };
        let feature = match &completion.payload {
            CompletionPayload::Lighting(_) => Some(AutoFeature::Lighting),
            CompletionPayload::Picture(_) => Some(AutoFeature::Picture),
            CompletionPayload::Settings(_) => Some(AutoFeature::Settings),
            _ => None,
        };
        let observing = self.observation.matches(&completion);
        let outcome = self.session.accept(completion);
        if outcome == Outcome::PictureLoaded
            && let Connection::Connected { generation } = self.session.connection()
            && let Some(editor) = self.session.picture()
        {
            self.picture.observed_picture(editor, *generation);
        }
        if observing && !matches!(outcome, Outcome::Ignored) {
            match &outcome {
                Outcome::Loaded => self.keys.sync_shortcut(self.session.keymap()),
                Outcome::LightingLoaded => {
                    if self.page == Page::Picture
                        && self.lighting.mode != Some(lighting::Mode::PerKey)
                        && !view::application::picture_is_displayed(&self.session)
                    {
                        self.page = Page::Lighting;
                    }
                }
                Outcome::MacroLoaded => {
                    let draft = self.session.macros().and_then(|editor| editor.draft());
                    if macro_before.as_ref() != draft {
                        self.macros.observe(macro_before.as_ref(), draft);
                    }
                }
                _ => {}
            }
            if matches!(
                outcome,
                Outcome::Loaded
                    | Outcome::LightingLoaded
                    | Outcome::SettingsLoaded
                    | Outcome::MacroLoaded
                    | Outcome::PictureLoaded
            ) {
                return self.continue_observation();
            }
            self.observation = Observation::default();
        }
        let refresh = self.link.advance(&mut self.session, &outcome);
        if matches!(outcome, Outcome::Failed(_) | Outcome::Conflict)
            && let Some(feature) = feature
        {
            self.autosave.cancel(feature);
            if feature == AutoFeature::Picture {
                self.picture.save_failed();
            }
        }
        match outcome {
            Outcome::Ignored => return Task::none(),
            Outcome::Loaded => {
                self.keys.sync_shortcut(self.session.keymap());
                self.notice = "Keymap loaded.".into();
            }
            Outcome::Saved => {
                self.keys.sync_shortcut(self.session.keymap());
                self.notice = "Assignments saved and read back.".into();
            }
            Outcome::LightingLoaded => self.notice = "Lighting loaded.".into(),
            Outcome::LightingSaved => self.notice = "Lighting applied.".into(),
            Outcome::PictureLoaded => {
                if self.lighting.mode == Some(lighting::Mode::PerKey) {
                    self.lighting.mode = None;
                }
                self.notice = "Key colors loaded.".into();
            }
            Outcome::PictureSaved => {
                if self.picture.applying_preview() {
                    self.picture.look_saved();
                    self.notice = "Look applied.".into();
                } else {
                    if let Some(editor) = self.session.picture() {
                        self.picture.ordinary_paint_saved(editor);
                    }
                    self.notice = "Key colors applied.".into();
                }
            }
            Outcome::SettingsLoaded => self.notice = "Settings loaded.".into(),
            Outcome::SettingsSaved => self.notice = "Setting saved and read back.".into(),
            Outcome::FactoryReset(result) => {
                if let Err(failure) = result {
                    self.closing = Closing::Open;
                    use byakko_core::contract::Recovery;
                    if matches!(failure.recovery, Recovery::Failed | Recovery::Unverified) {
                        self.picture = picture::Form::default();
                        self.lighting.mode = None;
                    }
                    let status = match failure.recovery {
                        Recovery::NotAttempted => "Reset was not sent.",
                        Recovery::Verified => "Reset was not sent. Original lighting restored.",
                        Recovery::Failed => {
                            "Reset was not sent. Read Lighting to check the current effect."
                        }
                        Recovery::Unverified => {
                            "Reset status unknown. Read or reconnect before editing."
                        }
                    };
                    self.notice = format!("{status} {}", failure.message);
                    return Task::none();
                }
                self.files.form.saved_capture = None;
                self.picture = picture::Form::default();
                self.lighting.mode = None;
                self.observation.after_factory_reset(&self.session);
                self.notice = "Reset sent. Refreshing the keyboard. The pre-reset capture is available in Diagnostics.".into();
            }
            Outcome::ArchiveCaptured => {
                self.files.form.saved_capture = None;
                self.notice =
                    "Captured in memory. Choose Save captured file to write it to disk.".into();
            }
            Outcome::ArchiveCaptureFailed(problem) => {
                self.closing = Closing::Open;
                self.notice = match problem {
                    byakko_core::library::archive::CaptureProblem::Capture(reason)
                    | byakko_core::library::archive::CaptureProblem::InvalidResult(reason) => {
                        reason
                    }
                };
                return Task::none();
            }
            Outcome::Continue(command) => return self.submit(Ok(command)),
            Outcome::MacroLoaded => {
                if let Some(slot) = self.new_macro.take() {
                    self.initialize_new_macro(&slot);
                }
                let draft = self.session.macros().and_then(|editor| editor.draft());
                if macro_before.as_ref() != draft {
                    self.macros.sync(draft);
                }
                self.notice = "Macro loaded.".into();
            }
            Outcome::MacroSaved => self.notice = "Macro saved and read back.".into(),
            Outcome::CatalogLoaded => {
                let result = self.recording.catalog_finished(&mut self.session);
                self.recording_notice(result, false);
                return self.load_page();
            }
            Outcome::CatalogFailed(reason) => {
                if !self.recording.pending() {
                    self.notice = format!("Macro discovery stopped: {reason}");
                }
                let result = self.recording.catalog_finished(&mut self.session);
                self.recording_notice(result, false);
                return Task::none();
            }
            Outcome::AssignmentSucceeded { macro_saved } => {
                self.macros.open(macros::Screen::Library);
                if let Some((slot, binding)) = self.assignment_binding.take() {
                    self.files.form.bindings.insert(slot, binding);
                }
                self.notice = if macro_saved {
                    "Macro saved and assigned."
                } else {
                    "Macro assigned."
                }
                .into()
            }
            Outcome::AssignmentFailed {
                macro_saved,
                problem,
            } => {
                self.assignment_binding = None;
                self.closing = Closing::Open;
                let reason = match problem {
                    WorkflowProblem::Device(problem) => problem_text(&problem),
                    WorkflowProblem::Validation(reason) => reason,
                };
                self.notice = format!(
                    "{} {reason}",
                    if macro_saved {
                        "Macro saved; assignment failed."
                    } else {
                        "Macro assignment failed."
                    }
                );
                return Task::none();
            }
            Outcome::PicturePreparationFailed {
                lighting_applied,
                problem,
            } => {
                self.closing = Closing::Open;
                let reason = match problem {
                    WorkflowProblem::Device(problem) => problem_text(&problem),
                    WorkflowProblem::Validation(reason) => reason,
                };
                self.notice = format!(
                    "{} {reason}",
                    if lighting_applied {
                        "Per-key lighting applied; loading its colors failed."
                    } else {
                        "Could not prepare per-key lighting."
                    }
                );
                return Task::none();
            }
            Outcome::Conflict => {
                self.assignment_binding = None;
                self.closing = Closing::Open;
                self.notice =
                    "The observed feature differs from your edit baseline. Edits are retained."
                        .into();
                return Task::none();
            }
            Outcome::Failed(problem) => {
                self.new_macro = None;
                self.assignment_binding = None;
                self.closing = Closing::Open;
                self.notice = problem_text(&problem);
                return Task::none();
            }
        }
        if let RefreshStep::Command(request) = refresh {
            self.submit(request.map(|command| *command))
        } else if self.closing == Closing::Waiting {
            self.close()
        } else if matches!(refresh, RefreshStep::Finished) {
            Task::none()
        } else {
            self.load_page()
        }
    }

    /// Only an explicitly added and confirmed empty slot gets a writable default count.
    fn initialize_new_macro(&mut self, slot: &str) {
        let count = self.session.macros().and_then(|editor| {
            let draft = editor.draft()?;
            (editor.slot() == slot
                && editor.status() == &Status::Ready
                && !editor.dirty()
                && draft.events.is_empty()
                && !editor
                    .capabilities()
                    .editable_repeat_counts
                    .contains(&draft.repeat_count))
            .then(|| *editor.capabilities().editable_repeat_counts.start())
        });
        if let Some(count) = count {
            self.notice = self
                .session
                .edit_macro(byakko_core::model::macros::Edit::Repeat(count))
                .err()
                .unwrap_or_default();
        }
    }

    fn close(&mut self) -> Task<Message> {
        self.reset_confirmation = None;
        self.transport_switch = None;
        self.tester.pause();
        if self.appearance.submitted.is_some() {
            self.closing = Closing::Waiting;
            return Task::none();
        }
        if let Some(saved) = self.appearance.update(appearance::Message::Cancel) {
            self.preview_appearance(saved);
        }
        self.keys.catalog.input = catalog::InputMode::Browse;
        self.link.invalidate_discovery();
        if self.host.busy() || !self.session.host().is_idle() {
            let outcome = self
                .host
                .stop(&mut self.session, self.link.executor(), None);
            self.host_notice(outcome);
            if self.host.busy() || !self.session.host().is_idle() {
                self.closing = Closing::Waiting;
                return Task::none();
            }
        }
        if self.session.recording() || self.recording.pending() {
            match self.recording.finish(&mut self.session, Instant::now()) {
                Ok(notice) => {
                    self.notice = notice;
                    self.macros
                        .sync(self.session.macros().and_then(|editor| editor.draft()));
                }
                Err(reason) => {
                    self.notice = reason;
                    return Task::none();
                }
            }
        }
        if self.session.busy() || self.files.busy() || self.link.settling() {
            self.closing = Closing::Waiting;
        } else if self.autosave.pending() {
            self.closing = Closing::Waiting;
            return self.flush_saves(Instant::now(), true);
        } else if self.has_unsaved_changes() {
            self.closing = Closing::ConfirmDiscard;
        } else {
            return iced::exit();
        }
        Task::none()
    }

    fn has_unsaved_changes(&self) -> bool {
        self.session.has_unsaved_changes()
    }

    fn subscription(&self) -> Subscription<Message> {
        let close = window::close_requests().map(|_| Message::Close);
        let mut subscriptions = vec![close];
        if self.closing == Closing::ConfirmDiscard {
            subscriptions.push(iced::keyboard::listen().filter_map(modal_escape));
        } else if self.reset_confirmation.is_some() {
            subscriptions.push(
                iced::keyboard::listen()
                    .filter_map(|event| modal_escape(event).map(|_| Message::CancelFactoryReset)),
            );
        } else if self.transport_switch.is_some() {
            subscriptions.push(
                iced::keyboard::listen().filter_map(|event| {
                    modal_escape(event).map(|_| Message::CancelTransportSwitch)
                }),
            );
        } else if self.menu_open {
            subscriptions.push(
                iced::keyboard::listen()
                    .filter_map(|event| modal_escape(event).map(|_| Message::DismissMenu)),
            );
        } else if self.appearance.open && self.appearance.submitted.is_none() {
            subscriptions.push(iced::keyboard::listen().filter_map(appearance_escape));
        }
        if let Some(notifications) = self
            .link
            .executor()
            .and_then(byakko_devices::Executor::notifications)
        {
            subscriptions.push(Subscription::run_with(notifications, |notifications| {
                iced::futures::stream::unfold(notifications.clone(), |notifications| async move {
                    notifications
                        .next()
                        .await
                        .map(|event| (Message::DeviceEvent(event), notifications))
                })
            }));
        }
        if self.observation.queued() && self.can_observe() {
            subscriptions
                .push(iced::time::every(Duration::from_millis(50)).map(Message::ObserveDevice));
        }
        if self.page == Page::Keys
            && self.keys.catalog.input == catalog::InputMode::Capture
            && !self.session.busy()
            && !self.files.busy()
            && !self.session.recording()
            && !self.recording.pending()
            && !self.host.busy()
        {
            subscriptions.push(iced::event::listen_with(|event, _, _| {
                input::catalog::capture(event)
                    .map(|message| Message::Keys(keymap::Message::Catalog(message)))
            }));
        }
        if self.session.recording() || self.recording.pending() {
            subscriptions.push(iced::event::listen_with(|event, status, _| {
                input::recording::captures(&event, status)
                    .then(|| Message::RecordingInput(event, Instant::now()))
            }));
        }
        if !self.session.recording()
            && (self.host.busy()
                || self.link.settling()
                || self.session.busy()
                || self.session.catalog_scanning()
                || (self.autosave.pending() && self.transport_switch.is_none()))
        {
            subscriptions.push(iced::time::every(Duration::from_millis(25)).map(Message::Poll));
        }
        if self.closing == Closing::Open
            && self.transport_switch.is_none()
            && self.link.monitoring()
            && (self.link.scan_requested()
                || self
                    .link
                    .executor()
                    .and_then(byakko_devices::Executor::notifications)
                    .is_none()
                || self.observation.unavailable)
            && !self.session.recording()
            && !self.recording.pending()
            && !self.session.busy()
            && !self.session.catalog_scanning()
            && !self.files.busy()
            && !self.autosave.pending()
            && !self.host.busy()
        {
            let cadence = if self.link.awaiting_discovery() || self.link.scan_requested() {
                Duration::from_millis(100)
            } else {
                Duration::from_secs(2)
            };
            subscriptions.push(iced::time::every(cadence).map(|_| Message::Scan));
        }
        if self.page == Page::Tester && self.tester.active() {
            subscriptions.push(iced::event::listen_with(|event, _, _| {
                Some(Message::Tester(tester::Message::Input(
                    event,
                    Instant::now(),
                )))
            }));
            if self.tester.native() {
                subscriptions.push(
                    iced::time::every(Duration::from_millis(10))
                        .map(|_| Message::Tester(tester::Message::Drain)),
                );
            }
        }
        Subscription::batch(subscriptions)
    }

    #[cfg(target_os = "linux")]
    fn input_access_rule(&self) -> Option<AccessRule> {
        use byakko_devices::hid::Bus;
        self.config.data_directory.as_ref()?;
        match self.link.selected_bus() {
            Some(Bus::Bluetooth) => Some(AccessRule::Bluetooth),
            Some(Bus::Usb) | None => Some(AccessRule::Receiver),
            Some(Bus::Other) => None,
        }
    }

    fn view(&self) -> Element<'_, Message> {
        crate::widget::focus_navigation::navigate(
            view::application::view(view::application::View {
                session: &self.session,
                appearance: &self.appearance,
                menu_open: self.menu_open,
                presence: self.link.presence(),
                selected_transport: self.link.selected(),
                monitor_transports: self.link.monitoring(),
                transport_scan_pending: self.link.scan_requested(),
                transport_opening: self.link.attaching(),
                #[cfg(target_os = "linux")]
                keyboard_access: self
                    .input_access_rule()
                    .map(|rule| (rule, &self.keyboard_access)),
                can_choose_transport: self.can_choose_transport(),
                confirm_transport_switch: self.transport_switch.is_some(),
                confirm_reset: self.reset_confirmation.is_some(),
                can_reset: self.can_reset(),
                bluetooth: self.link.selected_bus() == Some(byakko_devices::hid::Bus::Bluetooth),
                keys: &self.keys,
                macros: &self.macros,
                lighting: &self.lighting,
                host: &self.host_form,
                host_preparing: self.host.preparing(),
                audio_active: self.host.audio_active(),
                picture: &self.picture,
                files: &self.files.form,
                files_busy: self.files.busy(),
                names_available: self.files.can_save_labels(),
                tester: &self.tester,
                recording_options: self.recording.options(),
                recording_pending: self.recording.pending(),
                page: self.page,
                closing: self.closing,
                notice: &self.notice,
                has_unsaved_changes: self.has_unsaved_changes(),
                style: &self.style,
            }),
            !self.session.recording() && !self.recording.pending(),
            (self.page == Page::Keys && self.keys.catalog.input == catalog::InputMode::Capture)
                || self.session.recording()
                || self.recording.pending(),
        )
    }
    fn preview_appearance(
        &mut self,
        preferences: byakko_devices::storage::appearance::Preferences,
    ) {
        use byakko_devices::storage::appearance::Palette;
        self.style.theme = appearance::theme(&preferences);
        if preferences.palette == Palette::Default {
            self.style.palette = UiStyle::DEFAULT.palette;
        } else {
            let accent = appearance::colours(&preferences).accent;
            let color = iced::Color::from_rgb8(accent[0], accent[1], accent[2]);
            self.style.palette.selected_background = Some(color);
            self.style.palette.selected_text =
                Some(iced::theme::palette::Pair::new(color, iced::Color::WHITE).text);
        }
    }

    fn save_appearance(&mut self) -> Task<Message> {
        let preferences = match self.appearance.begin_apply() {
            Ok(preferences) => preferences,
            Err(_) => return Task::none(),
        };
        let Some(directory) = self.config.data_directory.clone() else {
            self.appearance.accept(Ok(()));
            return Task::none();
        };
        // Preferences are a local file operation, independent of the device executor.
        let (sender, receiver) = iced::futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let result = byakko_devices::storage::appearance::save(&directory, &preferences);
            let _ = sender.send(result);
        });
        Task::perform(
            async move {
                receiver
                    .await
                    .unwrap_or_else(|_| Err("Could not save application colours.".into()))
            },
            Message::AppearanceSaved,
        )
    }
}

fn appearance_escape(event: iced::keyboard::Event) -> Option<Message> {
    modal_escape(event).map(|_| Message::Appearance(appearance::Message::Cancel))
}

fn modal_escape(event: iced::keyboard::Event) -> Option<Message> {
    match event {
        iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            repeat: false,
            ..
        } => Some(Message::KeepEditing),
        _ => None,
    }
}

fn needs_read<F: byakko_core::editor::Feature>(editor: &byakko_core::editor::Editor<F>) -> bool {
    editor.status() == &Status::Unloaded
        || (!editor.dirty()
            && matches!(
                editor.status(),
                Status::Unverified {
                    problem: Problem::ReadRequired
                }
            ))
}

#[cfg(test)]
mod tests;
