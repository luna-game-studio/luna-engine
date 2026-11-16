//! Hashes the compiler's own sources into `LUNA_TSC_SOURCES`: what it emits follows from them,
//! so a library's fingerprint takes them where it would take a version.

use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=src");
    let mut files = Vec::new();
    walk(Path::new("src"), &mut files);
    files.sort();
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for path in files {
        let text = std::fs::read(&path).unwrap();
        let name = path.to_string_lossy().replace('\\', "/");
        for bytes in [name.as_bytes(), &text] {
            for &b in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
                h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    println!("cargo::rustc-env=LUNA_TSC_SOURCES={h:016x}");
}

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for item in std::fs::read_dir(dir).unwrap().flatten() {
        let path = item.path();
        match path.is_dir() {
            true => walk(&path, out),
            false => out.push(path),
        }
    }
}
