// What sets the code luna-tsc emits, hashed: its own sources, those of the crates that code
// calls and whose layouts the host writes (`luna-script-rt`, `luna-script-num`, `luna-abi`),
// and the sources that read its inputs (`luna-format`, `luna-js-syntax`). The Rust syntax
// reader and the math library use versions from the lockfile.

/// The source directories the hash takes, below the engine's `crates/`.
pub const HASHED: [&str; 6] = [
    "luna-tsc/src",
    "luna-script-rt/src",
    "luna-abi/src",
    "luna-format/src",
    "luna-js-syntax/src",
    "luna-script-num/src",
];

/// Hashes [`HASHED`] below `crates` and the locked sources of the external compiler inputs.
pub fn compiler_hash(crates: &std::path::Path, lock: &str) -> String {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for item in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = item.path();
            match path.is_dir() {
                true => walk(&path, out),
                false => out.push(path),
            }
        }
    }
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut part = |bytes: &[u8]| {
        for &b in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for dir in HASHED {
        let mut files = Vec::new();
        walk(&crates.join(dir), &mut files);
        files.sort();
        for path in files {
            let name = path.strip_prefix(crates).unwrap_or(&path);
            part(name.to_string_lossy().replace('\\', "/").as_bytes());
            part(&std::fs::read(&path).unwrap_or_default());
        }
    }
    let mut hashed_package = false;
    for line in lock.lines() {
        match line {
            "[[package]]" => hashed_package = false,
            "name = \"libm\"" | "name = \"syn\"" => {
                hashed_package = true;
                part(line.as_bytes());
            }
            _ if hashed_package
                && (line.starts_with("version = ") || line.starts_with("source = ")) =>
            {
                part(line.as_bytes());
            }
            _ => {}
        }
    }
    format!("{h:016x}")
}
