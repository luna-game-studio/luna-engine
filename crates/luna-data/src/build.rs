//! For build scripts: a crate whose code reads a TOML file on the web, where no TOML parser is
//! linked, includes the file's JSON form instead.

use std::path::Path;

/// Writes the TOML file at `path` (relative to the crate; an absolute path is refused) as JSON
/// to `OUT_DIR/<path>.json` (`strings/en.strings.toml` to `OUT_DIR/strings/en.strings.toml.json`)
/// and has Cargo run the build script again when the file changes. Each `..` of `path` is `up` there, so the file stays
/// below `OUT_DIR` (`../x/module.toml` to `OUT_DIR/up/x/module.toml.json`). A file that does not
/// read fails the build with every error at its `path:line:col`.
pub fn json(path: &str) {
    assert!(
        Path::new(path).is_relative(),
        "{path}: a path relative to the crate, so its JSON is written below OUT_DIR"
    );
    println!("cargo:rerun-if-changed={path}");
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let item = crate::toml::parse(&text).unwrap_or_else(|errors| {
        let lines: Vec<String> = errors.iter().map(|d| format!("{path}:{d}")).collect();
        panic!("{}", lines.join("\n"))
    });
    let out = Path::new(&std::env::var("OUT_DIR").expect("a build script has OUT_DIR"))
        .join(format!("{}.json", out_path(path)));
    std::fs::create_dir_all(out.parent().expect("a file has a directory"))
        .and_then(|()| std::fs::write(&out, crate::json::write(&item)))
        .unwrap_or_else(|e| panic!("{}: {e}", out.display()));
}

/// `path` with each `..` as `up`.
fn out_path(path: &str) -> String {
    let parts: Vec<&str> = path
        .split('/')
        .map(|p| if p == ".." { "up" } else { p })
        .collect();
    parts.join("/")
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_path_above_the_crate_is_written_below_out_dir() {
        assert_eq!(
            super::out_path("../../x/module.toml"),
            "up/up/x/module.toml"
        );
        assert_eq!(super::out_path("module.toml"), "module.toml");
    }

    #[test]
    #[should_panic(expected = "/x/module.toml: a path relative to the crate")]
    fn an_absolute_path_is_refused() {
        super::json("/x/module.toml");
    }
}
