//! Writes every TOML doc file and manifest, and every JSON API description, of the workspace
//! as `.luna` beside it, and checks the text reads back as what the old file held.

use std::path::{Path, PathBuf};

use luna_app::{ApiDesc, DocEntry, ModuleManifest, parse_doc_file};
use serde::{Deserialize, Serialize};

fn files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if p.is_dir() {
            if name != "target" && name != "node_modules" && !name.starts_with('.') {
                files(&p, ext, out);
            }
        } else if name.ends_with(ext)
            && !["Cargo.toml", "cbindgen.toml", "clippy.toml", "rustfmt.toml"].contains(&&*name)
        {
            out.push(p);
        }
    }
}

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The TOML file's leading comment lines as `//` comments.
fn head_comments(text: &str) -> String {
    text.lines()
        .take_while(|l| l.starts_with('#'))
        .map(|l| format!("//{}\n", &l[1..]))
        .collect()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DocFile {
    #[serde(default)]
    entry: Vec<DocEntry>,
}

#[test]
fn doc_files_parse_into_the_same_entries_their_toml_did() {
    let mut found = Vec::new();
    files(&crates(), ".toml", &mut found);
    let docs: Vec<_> = found
        .into_iter()
        .filter(|p| p.parent().unwrap().file_name().unwrap() == "docs")
        .collect();
    assert_eq!(docs.len(), 32, "{docs:?}");
    for path in docs {
        let toml_text = std::fs::read_to_string(&path).unwrap();
        let old: DocFile = toml::from_str(&toml_text).unwrap();
        let doc = luna_format::to_document(&old, "docs").unwrap();
        let text = head_comments(&toml_text) + &luna_format::write(&doc);
        let new = parse_doc_file(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(new == old.entry, "{}", path.display());
        std::fs::write(path.with_extension("luna"), text).unwrap();
    }
}

#[test]
fn manifests_read_as_their_toml_did() {
    let mut found = Vec::new();
    files(&crates(), ".toml", &mut found);
    let manifests: Vec<_> = found
        .into_iter()
        .filter(|p| p.parent().unwrap().file_name().unwrap() != "docs")
        .collect();
    assert_eq!(manifests.len(), 12, "{manifests:?}");
    for path in manifests {
        let toml_text = std::fs::read_to_string(&path).unwrap();
        let old: ModuleManifest = toml::from_str(&toml_text).unwrap();
        let text = head_comments(&toml_text) + &old.to_text();
        let new =
            ModuleManifest::from_text(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(new, old, "{}", path.display());
        std::fs::write(path.with_extension("luna"), text).unwrap();
    }
}

#[test]
fn api_descriptions_read_as_their_json_did() {
    let mut found = Vec::new();
    files(&crates(), ".json", &mut found);
    let apis: Vec<_> = found
        .into_iter()
        .filter(|p| p.parent().unwrap().file_name().unwrap() == "api")
        .collect();
    assert_eq!(apis.len(), 58, "{apis:?}");
    for path in apis {
        let json = std::fs::read_to_string(&path).unwrap();
        let old = ApiDesc::parse(&json).unwrap();
        let text = old.to_text().unwrap();
        let new = ApiDesc::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let plain: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(new.description(), &plain, "{}", path.display());
        let stem = path.to_string_lossy().trim_end_matches(".json").to_string();
        std::fs::write(format!("{stem}.luna"), text).unwrap();
    }
}
