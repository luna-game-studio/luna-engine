//! For build scripts: a crate whose code reads a TOML file on the web, where no TOML parser is
//! linked, includes the file's JSON form instead.

use std::path::Path;

/// Writes the TOML file at `path` (relative to the crate) as JSON to `OUT_DIR/<file name>.json`
/// and has Cargo run the build script again when the file changes. A file that does not read
/// fails the build with every error at its `path:line:col`.
pub fn json(path: &str) {
    println!("cargo:rerun-if-changed={path}");
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let item = crate::toml::parse(&text).unwrap_or_else(|errors| {
        let lines: Vec<String> = errors.iter().map(|d| format!("{path}:{d}")).collect();
        panic!("{}", lines.join("\n"))
    });
    let name = Path::new(path)
        .file_name()
        .expect("a file")
        .to_string_lossy();
    let out = Path::new(&std::env::var("OUT_DIR").expect("a build script has OUT_DIR"))
        .join(format!("{name}.json"));
    std::fs::write(&out, crate::json::write(&item))
        .unwrap_or_else(|e| panic!("{}: {e}", out.display()));
}
