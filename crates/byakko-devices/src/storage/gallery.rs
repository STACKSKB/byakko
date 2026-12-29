//! Named, per-user configuration and lighting snapshots.
use byakko_core::editor::{keymap_presets::KeyPreset, picture::Colors};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "gallery.json";
const VERSION: u32 = 1;
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 80;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Configuration,
    Lighting,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedLook {
    pub colors: Colors,
    pub brush: Option<[u8; 3]>,
    pub random_color: bool,
}

#[derive(Clone, Debug)]
pub enum Entry {
    Configuration(KeyPreset),
    Lighting(SavedLook),
}

pub enum Edit {
    Create {
        name: String,
        entry: Entry,
    },
    Rename {
        kind: Kind,
        from: String,
        to: String,
    },
    Delete {
        kind: Kind,
        name: String,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    version: u32,
    revision: u64,
    configurations: BTreeMap<String, KeyPreset>,
    lighting: BTreeMap<String, SavedLook>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            version: VERSION,
            revision: 0,
            configurations: BTreeMap::new(),
            lighting: BTreeMap::new(),
        }
    }
}

impl Catalog {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn names(&self, kind: Kind) -> Vec<String> {
        match kind {
            Kind::Configuration => self.configurations.keys().cloned().collect(),
            Kind::Lighting => self.lighting.keys().cloned().collect(),
        }
    }

    pub fn entry(&self, kind: Kind, name: &str) -> Option<Entry> {
        match kind {
            Kind::Configuration => self
                .configurations
                .get(name)
                .cloned()
                .map(Entry::Configuration),
            Kind::Lighting => self.lighting.get(name).cloned().map(Entry::Lighting),
        }
    }

    pub fn contains(&self, kind: Kind, name: &str) -> bool {
        match kind {
            Kind::Configuration => self.configurations.contains_key(name),
            Kind::Lighting => self.lighting.contains_key(name),
        }
    }

    fn edit(&mut self, edit: Edit) -> Result<(), String> {
        match edit {
            Edit::Create { name, entry } => match entry {
                Entry::Configuration(preset) => insert(&mut self.configurations, name, preset),
                Entry::Lighting(look) => insert(&mut self.lighting, name, look),
            },
            Edit::Rename { kind, from, to } => match kind {
                Kind::Configuration => rename(&mut self.configurations, &from, to),
                Kind::Lighting => rename(&mut self.lighting, &from, to),
            },
            Edit::Delete { kind, name } => match kind {
                Kind::Configuration => delete(&mut self.configurations, &name),
                Kind::Lighting => delete(&mut self.lighting, &name),
            },
        }
    }
}

pub fn name(input: &str) -> Result<String, String> {
    let name = input.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(format!(
            "Enter a name of 1 to {MAX_NAME_CHARS} characters on one line."
        ));
    }
    Ok(name.to_owned())
}

fn insert<T>(entries: &mut BTreeMap<String, T>, new: String, entry: T) -> Result<(), String> {
    check_unique(entries, &new, None)?;
    entries.insert(new, entry);
    Ok(())
}

fn rename<T>(entries: &mut BTreeMap<String, T>, from: &str, to: String) -> Result<(), String> {
    check_unique(entries, &to, Some(from))?;
    let entry = entries
        .remove(from)
        .ok_or("That saved item no longer exists.")?;
    entries.insert(to, entry);
    Ok(())
}

fn delete<T>(entries: &mut BTreeMap<String, T>, name: &str) -> Result<(), String> {
    entries
        .remove(name)
        .map(|_| ())
        .ok_or_else(|| "That saved item no longer exists.".into())
}

fn check_unique<T>(
    entries: &BTreeMap<String, T>,
    new: &str,
    old: Option<&str>,
) -> Result<(), String> {
    if name(new)? != new {
        return Err("Remove leading and trailing spaces from the name.".into());
    }
    let folded = new.to_lowercase();
    if entries
        .keys()
        .any(|key| old != Some(key.as_str()) && key.to_lowercase() == folded)
    {
        return Err("A saved item already uses that name. Choose another name.".into());
    }
    Ok(())
}

pub fn load(directory: &Path) -> Result<Catalog, String> {
    let path = directory.join(FILE);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Catalog::default()),
        Err(error) => {
            return Err(format!(
                "Could not open gallery {}: {error}",
                path.display()
            ));
        }
    };
    if !file
        .metadata()
        .map_err(|error| format!("Could not inspect gallery {}: {error}", path.display()))?
        .is_file()
    {
        return Err(format!("Gallery {} is not a regular file.", path.display()));
    }
    let catalog: Catalog = super::read_json(file, MAX_BYTES)
        .map_err(|error| format!("Could not read gallery {}: {error}", path.display()))?;
    if catalog.version != VERSION {
        return Err(format!(
            "Unsupported gallery version in {}.",
            path.display()
        ));
    }
    for kind in [Kind::Configuration, Kind::Lighting] {
        let mut folded = BTreeSet::new();
        for saved in catalog.names(kind) {
            if name(&saved).as_ref() != Ok(&saved) || !folded.insert(saved.to_lowercase()) {
                return Err(format!(
                    "Invalid or duplicate item names in {}.",
                    path.display()
                ));
            }
        }
    }
    Ok(catalog)
}

/// Read and update under one lock so opening a second window cannot overwrite
/// another window's changes or delete an item from an outdated selection.
pub fn save(directory: &Path, revision: u64, edit: Edit) -> Result<Catalog, String> {
    super::create_dir_all_durable(directory).map_err(|error| {
        format!(
            "Could not create gallery folder {}: {error}",
            directory.display()
        )
    })?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(".gallery.lock"))
        .map_err(|error| {
            format!(
                "Could not open gallery lock in {}: {error}",
                directory.display()
            )
        })?;
    lock.lock()
        .map_err(|error| format!("Could not lock gallery in {}: {error}", directory.display()))?;
    let mut catalog = load(directory)?;
    if catalog.revision != revision {
        return Err("The gallery changed on disk. Reload it before editing.".into());
    }
    catalog.edit(edit)?;
    catalog.revision = revision
        .checked_add(1)
        .ok_or("Gallery revision limit reached.")?;

    let bytes = serde_json::to_vec(&catalog).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The gallery is full. Delete a saved item before adding another.".into());
    }
    publish(directory, &bytes).map_err(|error| {
        format!(
            "Could not save gallery {}: {error}",
            directory.join(FILE).display()
        )
    })?;
    Ok(catalog)
}

fn publish(directory: &Path, bytes: &[u8]) -> io::Result<()> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let temporary = directory.join(format!(
        ".gallery-pending-{}-{stamp}-{}",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| replace(&temporary, &directory.join(FILE)));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result?;
    #[cfg(target_os = "linux")]
    super::sync_directory(directory)?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn replace(source: &Path, target: &Path) -> io::Result<()> {
    fs::rename(source, target)
}

#[cfg(target_os = "windows")]
fn replace(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let source: Vec<_> = source.as_os_str().encode_wide().chain([0]).collect();
    let target: Vec<_> = target.as_os_str().encode_wide().chain([0]).collect();
    // Both buffers are null-terminated and remain live for the call.
    let moved = unsafe {
        MoveFileExW(
            source.as_ptr(),
            target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
