//! Desktop diagnostic exports. A folder requests a fresh name on every save.
use std::{
    fs::File,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

pub fn save(destination: Option<&Path>, bytes: &[u8]) -> Result<PathBuf, String> {
    save_named(destination, bytes, "capture")
}

pub fn save_report(destination: Option<&Path>, bytes: &[u8]) -> Result<PathBuf, String> {
    save_named(destination, bytes, "session")
}

fn save_named(destination: Option<&Path>, bytes: &[u8], kind: &str) -> Result<PathBuf, String> {
    let path = match destination {
        Some(path) => std::path::absolute(path)
            .map_err(|error| format!("Invalid destination {}. {error}", path.display()))?,
        None => {
            let directory = super::user_data_dir()?.join("captures");
            super::create_dir_all_durable(&directory)
                .map_err(|error| save_error(&directory, error))?;
            directory
        }
    };
    let (path, mut file) = if path.is_dir() {
        let mut index = 1u64;
        loop {
            let candidate = path.join(format!("byakko-{kind}-{index}.json"));
            match File::create_new(&candidate) {
                Ok(file) => break (candidate, file),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => index += 1,
                Err(error) => return Err(save_error(&candidate, error)),
            }
        }
    } else {
        let file = File::create_new(&path).map_err(|error| save_error(&path, error))?;
        (path, file)
    };
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| {
            format!(
                "File {} may be incomplete. Choose another filename and retry. {error}",
                path.display()
            )
        })?;
    Ok(path)
}

fn save_error(path: &Path, error: io::Error) -> String {
    let advice = match error.kind() {
        ErrorKind::AlreadyExists => {
            "File already exists. Choose a new filename or an existing folder."
        }
        ErrorKind::NotFound | ErrorKind::NotADirectory => {
            "Choose an existing folder or create the missing folder first."
        }
        ErrorKind::PermissionDenied => {
            "Choose a writable folder or clear the field to use Byakko's default."
        }
        _ => "Check the folder and filename, then try again.",
    };
    format!(
        "Could not save file at {}. {advice} ({error})",
        path.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_denied_explains_the_local_destination() {
        let error = save_error(Path::new("locked.json"), ErrorKind::PermissionDenied.into());
        assert!(error.contains("locked.json") && error.contains("writable folder"));
    }
}
