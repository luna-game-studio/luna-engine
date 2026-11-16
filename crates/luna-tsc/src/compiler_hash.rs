// What sets the code luna-tsc emits, hashed: its own sources, those of the crates that code
// calls and whose layouts the host writes (`luna-script-rt`, `luna-abi`), of `luna-format`,
// which reads its inputs, and the locked versions of the parser it is built with (`oxc_*`,
// `syn`). Shared by the build script, which bakes it in, and the tests.

/// The crates whose sources the hash takes, below the engine's `crates/`.
pub const HASHED: [&str; 4] = ["luna-tsc", "luna-script-rt", "luna-abi", "luna-format"];

/// The hash of [`HASHED`]'s `src/` below `crates` and of the parser's versions `lock` (a
/// `Cargo.lock`) names, 16 hex digits.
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
    for krate in HASHED {
        let mut files = Vec::new();
        walk(&crates.join(krate).join("src"), &mut files);
        files.sort();
        for path in files {
            let name = path.strip_prefix(crates).unwrap_or(&path);
            part(name.to_string_lossy().replace('\\', "/").as_bytes());
            part(&std::fs::read(&path).unwrap_or_default());
        }
    }
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        let Some(name) = line.strip_prefix("name = \"") else {
            continue;
        };
        if name.starts_with("oxc") || name == "syn\"" {
            part(line.as_bytes());
            part(lines.next().unwrap_or_default().as_bytes());
        }
    }
    format!("{h:016x}")
}
