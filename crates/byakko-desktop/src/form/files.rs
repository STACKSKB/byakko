//! File paths and local names are frontend input, never device configuration.
use byakko_devices::storage::gallery::Catalog;
pub use byakko_devices::storage::gallery::Kind as GalleryKind;
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    ImportKeys,
    ExportKeys,
    ImportMacro,
    ExportMacro,
    ImportPicture,
    ExportPicture,
    LoadLabels,
    SaveLabels,
    ExportArchive,
    ExportReport,
    Gallery(GalleryOperation),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GalleryOperation {
    Load,
    Save(GalleryKind),
    Stage(GalleryKind),
    Rename(GalleryKind),
    Delete(GalleryKind),
}

#[derive(Clone, Debug)]
pub enum GalleryMessage {
    Toggle,
    Name(String),
    Select(String),
    AskDelete,
    CancelDelete,
}

#[derive(Default)]
pub struct GalleryForm {
    pub expanded: bool,
    pub name: String,
    pub selected: Option<String>,
    pub deleting: Option<String>,
}

impl GalleryForm {
    pub fn select(&mut self, name: Option<String>) {
        if let Some(name) = &name {
            self.name = name.clone();
        } else {
            self.name.clear();
        }
        self.selected = name;
        self.deleting = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nia87_playback_modes_share_the_named_slot_and_advertised_numbering() {
        let session = byakko_devices::nia87::application::session().unwrap();
        let caps = session.macros().unwrap().capabilities();
        let mut names = Form::default();
        let slot = &caps.slots[0];
        assert_eq!(slot.label, "Macro 1");
        for binding in caps
            .bindings
            .iter()
            .filter(|binding| binding.slot == slot.id)
        {
            assert_eq!(
                names.assignment_name(&binding.action, caps),
                Some("Macro 1")
            );
        }
        names.names.insert(slot.id.clone(), "Launch editor".into());
        for binding in caps
            .bindings
            .iter()
            .filter(|binding| binding.slot == slot.id)
        {
            assert_eq!(
                names.assignment_name(&binding.action, caps),
                Some("Launch editor")
            );
        }
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    Toggle,
    MacroPath(String),
    PicturePath(String),
    PresetPath(String),
    ArchivePath(String),
    Name(String),
    Gallery(GalleryKind, GalleryMessage),
    Begin(Operation),
    Capture,
}

#[derive(Default)]
pub struct Form {
    pub expanded: bool,
    pub macro_path: String,
    pub picture_path: String,
    pub preset_path: String,
    pub archive_path: String,
    pub saved_capture: Option<std::path::PathBuf>,
    pub saved_report: Option<std::path::PathBuf>,
    pub(crate) gallery_available: bool,
    pub(crate) gallery: Option<Catalog>,
    pub(crate) gallery_error: Option<String>,
    pub(crate) configurations: GalleryForm,
    pub(crate) looks: GalleryForm,
    pub(crate) names: BTreeMap<String, String>,
    pub(crate) saved_names: BTreeMap<String, String>,
    pub(crate) bindings: BTreeMap<String, String>,
}

impl Form {
    pub fn gallery_form(&self, kind: GalleryKind) -> &GalleryForm {
        match kind {
            GalleryKind::Configuration => &self.configurations,
            GalleryKind::Lighting => &self.looks,
        }
    }
    pub fn gallery_form_mut(&mut self, kind: GalleryKind) -> &mut GalleryForm {
        match kind {
            GalleryKind::Configuration => &mut self.configurations,
            GalleryKind::Lighting => &mut self.looks,
        }
    }

    /// Binding actions identify slots through advertised metadata, not wire indices.
    pub fn assignment_name<'a>(
        &'a self,
        action: &byakko_core::model::keymap::Action,
        capabilities: &'a byakko_core::model::macros::Capabilities,
    ) -> Option<&'a str> {
        let binding = capabilities
            .bindings
            .iter()
            .find(|binding| binding.action == *action)?;
        self.names
            .get(&binding.slot)
            .filter(|name| !name.trim().is_empty())
            .map(String::as_str)
            .or_else(|| {
                capabilities
                    .slots
                    .iter()
                    .find(|slot| slot.id == binding.slot)
                    .map(|slot| slot.label.as_str())
            })
    }
    pub fn name(&self, slot: &str) -> &str {
        self.names.get(slot).map_or("", String::as_str)
    }
    pub fn labels_dirty(&self) -> bool {
        self.names != self.saved_names
    }
    pub fn rename(&mut self, slot: &str, name: String) {
        if let Some(current) = self.names.get_mut(slot) {
            *current = name;
        }
    }
}
