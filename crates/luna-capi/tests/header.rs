use std::path::Path;

/// Set `LUNA_UPDATE_HEADER=1` to rewrite the checked-in header instead of failing.
#[test]
fn the_checked_in_header_matches_the_generated_one() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let config = cbindgen::Config::from_file(dir.join("cbindgen.toml")).unwrap();
    let mut generated = Vec::new();
    cbindgen::generate_with_config(dir, config)
        .expect("cbindgen generates the header")
        .write(&mut generated);
    let path = dir.join("include/luna.h");
    let current = std::fs::read(&path).unwrap_or_default();
    if current != generated {
        if std::env::var_os("LUNA_UPDATE_HEADER").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &generated).unwrap();
        } else {
            panic!("include/luna.h is stale; rerun with LUNA_UPDATE_HEADER=1 to regenerate it");
        }
    }
}
