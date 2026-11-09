//! The file system a file dialog browses: folder listings, new folders and path arithmetic.
//! Natively it is the OS's; the browser has none, so there every listing fails and nothing
//! exists.

use std::path::{Component, Path, PathBuf};

/// One entry of a folder listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    /// A folder (a link to a folder counts).
    pub dir: bool,
    /// A dot name, or the hidden attribute on Windows.
    pub hidden: bool,
    /// Last modification in seconds since the Unix epoch; 0 when unknown.
    pub modified: u64,
}

/// The entries of folder `dir`, in the order the OS gives them.
pub fn read_dir(dir: &str) -> Result<Vec<DirEntry>, String> {
    let read = std::fs::read_dir(dir).map_err(|e| format!("cannot list {dir}: {e}"))?;
    let mut out = Vec::new();
    for entry in read.flatten() {
        // Follows links; a broken one lists as a file.
        let Ok(meta) = std::fs::metadata(entry.path()).or_else(|_| entry.metadata()) else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        #[cfg(windows)]
        let hidden = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 2 != 0 || name.starts_with('.')
        };
        #[cfg(not(windows))]
        let hidden = name.starts_with('.');
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        out.push(DirEntry {
            name,
            dir: meta.is_dir(),
            hidden,
            modified,
        });
    }
    Ok(out)
}

pub fn is_dir(path: &str) -> bool {
    Path::new(path).is_dir()
}

pub fn is_file(path: &str) -> bool {
    Path::new(path).is_file()
}

/// Makes folder `path`; fails when it exists or its parent does not.
pub fn create_dir(path: &str) -> Result<(), String> {
    std::fs::create_dir(path).map_err(|e| format!("cannot create {path}: {e}"))
}

/// The process's working folder ("/" when it has none).
pub fn working_dir() -> String {
    std::env::current_dir().map_or_else(|_| "/".into(), |d| d.to_string_lossy().into_owned())
}

/// `path` made absolute: a leading `~` is the home folder, a relative path is joined to `base`,
/// and `.` and `..` are resolved without asking the file system (Godot's `expand_path` then
/// `simplify_path`).
pub fn absolute(base: &str, path: &str) -> String {
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"));
    let joined = match (path.strip_prefix('~'), home) {
        (Some(rest), Ok(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            Path::new(&home).join(rest.trim_start_matches(['/', '\\']))
        }
        _ => Path::new(base).join(path),
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out.to_string_lossy().into_owned()
}
