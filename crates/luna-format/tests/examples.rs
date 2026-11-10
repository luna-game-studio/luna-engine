//! The design's example files parse, and are already in the canonical writer's form.

use std::path::{Path, PathBuf};

fn examples() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "luna") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/assets-examples"),
        &mut out,
    );
    out.sort();
    out
}

#[test]
fn every_example_file_parses_and_is_written_back_unchanged() {
    let files = examples();
    assert!(files.len() >= 17, "found {} example files", files.len());
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        let doc = luna_format::parse(&text).unwrap_or_else(|e| panic!("{}:{e}", path.display()));
        let written = luna_format::write(&doc);
        if written != text {
            let line = written
                .lines()
                .zip(text.lines())
                .position(|(a, b)| a != b)
                .unwrap_or(written.lines().count().min(text.lines().count()));
            panic!(
                "{} is not canonical at line {}:\n  file:    {:?}\n  written: {:?}",
                path.display(),
                line + 1,
                text.lines().nth(line),
                written.lines().nth(line)
            );
        }
    }
}
