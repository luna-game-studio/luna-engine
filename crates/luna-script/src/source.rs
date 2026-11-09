//! Where a script module's files come from: its directory, or files handed over in memory
//! (the web build has no file system).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) enum Source {
    Dir(PathBuf),
    /// Text by path relative to the module's directory.
    Files(Arc<BTreeMap<String, String>>),
}

impl Source {
    /// The file at `path`, relative to the module's directory.
    pub(crate) fn read(&self, path: &str) -> Result<String, String> {
        match self {
            Source::Dir(dir) => {
                let p = dir.join(path);
                std::fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))
            }
            Source::Files(files) => files
                .get(path)
                .cloned()
                .ok_or_else(|| format!("the module has no file `{path}`")),
        }
    }
}
