//! Streams across an unload and a reload: an unloaded stream's parsed packets go with its file,
//! so a player started on the stub has nothing to show, and that player plays once the stream
//! reloads. The tests move the clock of `luna.resource` and never sleep.

use std::path::PathBuf;

use luna_ecs::Entity;
use luna_resource::{ResourceModule, advance_clock};
use luna_scene::{ASSETS, Asset, AssetSettings, AssetsModule, SceneModule};
use luna_ui::draw::PIXELS_BLOB;
use luna_ui::testing::UiTestApp;
use luna_ui::{UiVideo, UiVideoStream};
use luna_video::*;
use serde_json::json;

const SAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/a420.ogv");

/// The UI harness with `luna.video` over a fresh project named after `test` that imported the
/// sample as `clip.ogv`; returns it and the stream. The watch system is off.
fn app(test: &str) -> (UiTestApp, Entity) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("video-residency-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(SAMPLE, root.join("clip.ogv")).unwrap();
    let mut ui = UiTestApp::new();
    ui.app.add_module(ResourceModule::default()).unwrap();
    ui.app.add_module(SceneModule).unwrap();
    ui.app
        .add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    ui.app.add_module(VideoModule).unwrap();
    let s = ui.app.registry.find_singleton(ASSETS).unwrap();
    ui.app
        .registry
        .get_mut::<AssetSettings>(s)
        .unwrap()
        .watch_ms = 0;
    let out = ui.app.invoke("asset.import", json!({ "path": "clip.ogv" }));
    let stream = Entity::from_bits(out.unwrap()["asset"].as_u64().unwrap()).unwrap();
    (ui, stream)
}

/// Moves the clock `ms` ahead and runs a frame, which sweeps once a second passed since the
/// last sweep; an import nothing used for 10 s goes then.
fn after(ui: &mut UiTestApp, ms: u64) {
    advance_clock(&ui.app.registry, ms);
    ui.step();
}

fn state(ui: &UiTestApp, asset: Entity) -> u32 {
    ui.app.registry.get::<Asset>(asset).unwrap().state
}

fn player(ui: &mut UiTestApp, s: Entity) -> Entity {
    let p = ui.spawn("video_player", ui.root);
    ui.get_mut::<UiVideo>(p).stream = Some(s);
    p
}

/// The pixels the player's texture holds, if it has one.
fn shown(ui: &mut UiTestApp, p: Entity) -> Option<Vec<u8>> {
    let t = ui.get::<UiVideo>(p).texture?;
    let blob = ui.registry().register_blob(PIXELS_BLOB);
    ui.registry().blob(t, blob).map(<[u8]>::to_vec)
}

/// Frame `f` of the sample, decoded on its own.
fn frame(f: usize) -> Vec<u8> {
    let file = std::fs::read(SAMPLE).unwrap();
    let track = Media::parse(&file).unwrap().video.unwrap();
    VideoCursor::new(track).unwrap().seek(f).unwrap().rgba()
}

#[test]
fn an_unloaded_stream_drops_its_parsed_packets() {
    let (mut ui, stream) = app("unload");
    let first = player(&mut ui, stream);
    ui.step();
    assert_eq!(shown(&mut ui, first), Some(frame(0)));
    ui.registry().despawn(first);
    after(&mut ui, 11_000);
    after(&mut ui, 11_000);
    assert_eq!(state(&ui, stream), Asset::UNLOADED);

    let p = player(&mut ui, stream);
    ui.step();
    assert_eq!(shown(&mut ui, p), None, "nothing parsed is left to show");
    assert_eq!(
        ui.get::<UiVideoStream>(stream).length,
        3.0,
        "described still"
    );
    assert_eq!(ui.get::<VideoStream>(stream).frames, 36);
}

#[test]
fn a_player_of_a_stream_that_reloads_plays() {
    let (mut ui, stream) = app("reload");
    after(&mut ui, 11_000);
    assert_eq!(state(&ui, stream), Asset::UNLOADED);
    // Code starts a player on the stub without loading it.
    let p = player(&mut ui, stream);
    ui.get_mut::<UiVideo>(p).playing = true;
    ui.step();

    after(&mut ui, 1_000);
    assert_eq!(state(&ui, stream), Asset::READY, "the player holds it");
    ui.step();
    assert_eq!(shown(&mut ui, p), Some(frame(0)));
    ui.advance(0.5);
    assert_eq!(ui.get::<UiVideo>(p).position, 0.5);
    assert_eq!(shown(&mut ui, p), Some(frame(6)));
}
