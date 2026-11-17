//! What the parser may use of the engine: nothing but `luna-js-num`.

use std::fs;
use std::path::Path;

#[test]
fn the_parser_uses_nothing_of_the_engine() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/syntax");
    let mut pending = vec![root.clone()];
    let mut read = 0;
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            read += 1;
            for (number, line) in text.lines().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                let leaves = code.contains("crate::") && !code.contains("crate::syntax");
                let name = path.strip_prefix(&root).unwrap().display();
                assert!(!leaves, "{name}:{}: {line}", number + 1);
            }
        }
    }
    assert!(read > 5, "the module's files are read");
    // And the compiler holds the module to no `unsafe`.
    let module = fs::read_to_string(root.join("mod.rs")).unwrap();
    assert!(module.contains("#![forbid(unsafe_code)]"));
}
