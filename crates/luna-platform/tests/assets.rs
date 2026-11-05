use luna_platform::{AssetError, Assets};

#[test]
fn asset_paths_resolve_under_the_root() {
    let assets = Assets::new("game/assets/");
    assert_eq!(
        assets.resolve("textures/brick.png").unwrap(),
        "game/assets/textures/brick.png"
    );
}

#[test]
fn dot_and_empty_segments_are_dropped() {
    let assets = Assets::new("assets");
    assert_eq!(
        assets.resolve("./a//b/./c.txt").unwrap(),
        "assets/a/b/c.txt"
    );
}

#[test]
fn paths_that_could_escape_the_root_are_rejected() {
    let assets = Assets::new("assets");
    for bad in [
        "",
        ".",
        "../secret",
        "a/../../b",
        "/etc/passwd",
        "C:/x",
        "a\\b",
    ] {
        assert!(
            matches!(assets.resolve(bad), Err(AssetError::InvalidPath(_))),
            "`{bad}` should be rejected"
        );
    }
}

#[test]
fn default_root_is_assets() {
    assert_eq!(Assets::default().resolve("a.txt").unwrap(), "assets/a.txt");
}

fn fixtures() -> Assets {
    Assets::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/assets"))
}

#[test]
fn reading_an_existing_file_yields_its_bytes_exactly_once() {
    let request = fixtures().read_bytes("sub/hello.txt");
    assert_eq!(request.poll(), Some(Ok(b"hello luna\n".to_vec())));
    assert_eq!(request.poll(), None);
}

#[test]
fn reading_a_missing_file_reports_not_found() {
    let request = fixtures().read_bytes("sub/missing.bin");
    assert!(matches!(request.poll(), Some(Err(AssetError::NotFound(_)))));
}

#[test]
fn reading_an_invalid_path_reports_invalid_path_without_touching_the_disk() {
    let request = fixtures().read_bytes("../Cargo.toml");
    assert!(matches!(
        request.poll(),
        Some(Err(AssetError::InvalidPath(_)))
    ));
}
