//! Ogg files imported as video streams through `luna.assets`.

use std::path::PathBuf;

use luna_app::CapError;
use luna_ecs::Entity;
use luna_scene::{AssetsModule, SceneModule};
use luna_ui::testing::UiTestApp;
use luna_ui::{UiVideo, UiVideoStream};
use luna_video::*;
use serde_json::json;

const SAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/a420.ogv");

/// The UI harness with `luna.video` over a fresh project named after `test`.
fn app(test: &str) -> (UiTestApp, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("video-import-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut ui = UiTestApp::new();
    ui.app.add_module(SceneModule).unwrap();
    ui.app
        .add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    ui.app.add_module(VideoModule).unwrap();
    (ui, root)
}

#[test]
fn an_ogv_imports_as_a_video_stream_the_player_plays() {
    let (mut ui, root) = app("ogv");
    std::fs::copy(SAMPLE, root.join("clip.ogv")).unwrap();
    let out = ui
        .app
        .invoke("asset.import", json!({ "path": "clip.ogv" }))
        .unwrap();
    let stream = Entity::from_bits(out["asset"].as_u64().unwrap()).unwrap();
    let info = ui.get::<VideoStream>(stream);
    assert_eq!((info.width, info.height, info.frames), (120, 68, 36));
    assert_eq!(ui.get::<UiVideoStream>(stream).length, 3.0);
    let blob = ui.registry().register_blob(OGG_BLOB);
    let sample = std::fs::read(SAMPLE).unwrap();
    assert_eq!(ui.registry().blob(stream, blob), Some(&sample[..]));
    let description = std::fs::read_to_string(root.join("clip.ogv.import.toml")).unwrap();
    assert!(
        description.contains("importer = \"luna.video.ogv\"\n"),
        "{description}"
    );

    let screen = ui.root;
    let player = ui.spawn("video_player", screen);
    ui.get_mut::<UiVideo>(player).stream = Some(stream);
    ui.step();
    let texture = ui.get::<UiVideo>(player).texture.expect("a frame shown");
    let pixels = ui.registry().register_blob(luna_ui::draw::PIXELS_BLOB);
    let first = VideoCursor::new(Media::parse(&sample).unwrap().video.unwrap())
        .unwrap()
        .seek(0)
        .unwrap()
        .rgba();
    assert_eq!(ui.registry().blob(texture, pixels), Some(&first[..]));

    std::fs::write(root.join("bad.ogv"), "not a video").unwrap();
    let err = ui
        .app
        .invoke("asset.import", json!({ "path": "bad.ogv" }))
        .unwrap_err();
    assert!(matches!(err, CapError::InvalidArgs(_)), "{err}");
}

#[test]
fn the_video_module_keeps_the_module_contract_with_the_importer_registered() {
    let with_assets = || app("contract").0.app;
    luna_app::testing::check_module(with_assets, VIDEO).unwrap();
    luna_app::testing::check_docs(with_assets, VIDEO).unwrap();
}
