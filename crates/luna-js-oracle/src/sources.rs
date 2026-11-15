//! Where the sources of official QuickJS are: the build script and the crate both ask.

use std::path::PathBuf;

/// The script that fetches official QuickJS at the pinned commit.
const FETCH: &str = "tools/fetch-js-sources.sh";

/// Where official QuickJS is: `quickjs` in `named`, the directory `LUNA_JS_SOURCES` is
/// set to, or in `~/.cache/luna`. Fails, naming the script that fetches it, when it is
/// not there.
pub fn sources_in(named: Option<PathBuf>) -> Result<PathBuf, String> {
    let root = match named {
        Some(root) => root,
        None => {
            let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
            PathBuf::from(home).join(".cache/luna")
        }
    };
    let quickjs = root.join("quickjs");
    match quickjs.join("quickjs.c").is_file() {
        true => Ok(quickjs),
        false => Err(format!(
            "official QuickJS is not at {}: run {FETCH}",
            quickjs.display()
        )),
    }
}
