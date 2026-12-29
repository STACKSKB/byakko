//! Window-level intents, navigation and close presentation state.
use super::{
    appearance, files, host, keymap, lighting, macros, picture, recording, settings, tester,
};
use iced::Event;
use std::time::Instant;
#[derive(Clone, Debug)]
pub enum Message {
    Appearance(appearance::Message),
    AppearanceSaved(Result<(), String>),
    Files(files::Message),
    FileComplete(crate::controller::files::Completion),
    Keys(keymap::Message),
    Macros(macros::Message),
    Lighting(lighting::Message),
    Host(host::Message),
    Picture(picture::Message),
    Settings(settings::Message),
    Record(recording::Message),
    RecordingInput(Event, Instant),
    Tester(tester::Message),
    Page(Page),
    Read,
    Save,
    Revert,
    Poll(Instant),
    Scan,
    ToggleMenu,
    DismissMenu,
    RefreshTransports,
    #[cfg(target_os = "linux")]
    EnableKeyboardAccess(AccessRule),
    #[cfg(target_os = "linux")]
    ReviewInputAccess,
    #[cfg(target_os = "linux")]
    CancelInputAccess,
    #[cfg(target_os = "linux")]
    KeyboardAccessFinished(Result<String, String>),
    ChooseTransport(String),
    RequestFactoryReset,
    ConfirmFactoryReset,
    CancelFactoryReset,
    ConfirmTransportSwitch,
    CancelTransportSwitch,
    ObserveDevice(Instant),
    DeviceEvent(byakko_devices::notifications::Event),
    Close,
    Discard,
    KeepEditing,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessRule {
    Usb,
    Receiver,
    Bluetooth,
}

#[cfg(target_os = "linux")]
impl AccessRule {
    pub fn bus(self) -> byakko_devices::hid::Bus {
        use byakko_devices::hid::Bus;
        match self {
            Self::Usb | Self::Receiver => Bus::Usb,
            Self::Bluetooth => Bus::Bluetooth,
        }
    }
}

#[cfg(target_os = "linux")]
#[derive(Default, Debug, PartialEq)]
pub enum KeyboardAccess {
    #[default]
    Idle,
    Confirm(AccessRule),
    Pending(AccessRule),
    Finished(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Keys,
    Macros,
    Lighting,
    Picture,
    Settings,
    Archive,
    Tester,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Closing {
    Open,
    Waiting,
    ConfirmDiscard,
}
