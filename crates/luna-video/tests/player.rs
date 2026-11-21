//! `luna.video` playing the sample file through the UI's video player: the stream's length and
//! format, the exact frame at every position the player reaches (playing, seeking, looping, at
//! double speed), the audio handed on, and cleanup.

use luna_app::App;
use luna_ecs::Entity;
use luna_ui::UiModule;
use luna_ui::draw::{PIXELS_BLOB, UiTexture};
use luna_ui::testing::UiTestApp;
use luna_video::*;

mod common;

fn file() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/a420.ogv")).unwrap()
}

fn app() -> UiTestApp {
    let mut ui = UiTestApp::new();
    ui.app.add_module(VideoModule).unwrap();
    ui
}

fn stream(ui: &mut UiTestApp, bytes: Vec<u8>) -> Entity {
    let s = ui.registry().spawn((UiVideoStream::default(),));
    let blob = ui.registry().register_blob(OGG_BLOB);
    ui.registry().set_blob(s, blob, bytes);
    s
}

fn player(ui: &mut UiTestApp, s: Entity) -> Entity {
    let screen = ui.root;
    let p = ui.spawn("video_player", screen);
    ui.get_mut::<UiVideo>(p).stream = Some(s);
    p
}

/// The pixels the player's texture holds.
fn shown(ui: &mut UiTestApp, p: Entity) -> Vec<u8> {
    let t = ui.get::<UiVideo>(p).texture.expect("a texture");
    let blob = ui.registry().register_blob(PIXELS_BLOB);
    ui.registry().blob(t, blob).unwrap().to_vec()
}

/// Frame `f` of the sample, decoded on its own.
fn frame(f: usize) -> Vec<u8> {
    let track = Media::parse(&file()).unwrap().video.unwrap();
    VideoCursor::new(track).unwrap().seek(f).unwrap().rgba()
}

#[test]
fn the_player_kind_is_added_by_the_video_module() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    assert!(luna_ui::spawn(ui.registry(), "video_player", Some(root)).is_err());

    ui.app.add_module(VideoModule).unwrap();
    let player = ui.spawn("video_player", root);
    assert_eq!(ui.get::<UiVideo>(player).speed_scale, 1.0);
}

#[test]
fn a_saved_scene_keeps_its_video_player_settings() {
    let mut ui = app();
    ui.app.add_module(luna_scene::SceneModule).unwrap();
    let result = ui
        .app
        .invoke(
            "scene.load",
            serde_json::json!({
                "scene": {
                    "scene": {
                        "id": "q5p7tre7gk",
                        "luna-ui::UiVideo": { "speed_scale": 1.5 }
                    }
                }
            }),
        )
        .unwrap();
    let player = Entity::from_bits(result["root"].as_u64().unwrap()).unwrap();
    assert_eq!(ui.get::<UiVideo>(player).speed_scale, 1.5);
}

#[test]
fn a_video_player_tells_whether_it_plays() {
    use luna_ui::a11y::accesskit::Role;
    let mut ui = app();
    let p = ui.spawn("video_player", ui.root);
    ui.step();
    let tree = ui.a11y_tree();
    assert_eq!(tree.node(p).role(), Role::Video);
    assert_eq!(tree.node(p).value(), Some("stopped"));
    ui.get_mut::<UiVideo>(p).playing = true;
    ui.step();
    assert_eq!(ui.a11y_tree().node(p).value(), Some("playing"));
    ui.get_mut::<UiVideo>(p).paused = true;
    ui.step();
    assert_eq!(ui.a11y_tree().node(p).value(), Some("paused"));
}

#[test]
fn a_stream_gets_its_length_rate_and_format() {
    let mut ui = app();
    let s = stream(&mut ui, file());
    ui.step();
    let st = ui.get::<UiVideoStream>(s);
    assert_eq!((st.length, st.fps), (3.0, 12.0));
    let info = ui.get::<VideoStream>(s);
    assert_eq!((info.width, info.height, info.frames), (120, 68, 36));
    assert_eq!(
        (info.sample_rate, info.channels, info.failed),
        (11025, 1, false)
    );

    let bad = stream(&mut ui, b"not a video".to_vec());
    let huge = stream(&mut ui, common::declaring(16384, 16384));
    ui.step();
    assert!(ui.get::<VideoStream>(bad).failed);
    assert!(ui.get::<VideoStream>(huge).failed, "over 8K");
}

#[test]
fn the_player_shows_the_exact_frame_at_its_position() {
    let mut ui = app();
    let s = stream(&mut ui, file());
    let p = player(&mut ui, s);
    ui.step();
    let t = ui.get::<UiVideo>(p).texture.unwrap();
    let tex = ui.get::<UiTexture>(t);
    assert_eq!((tex.width, tex.height), (120, 68));
    assert_eq!(shown(&mut ui, p), frame(0));
    ui.step();
    assert_eq!(ui.size(p), [120.0, 68.0], "the picture sizes the node");

    ui.get_mut::<UiVideo>(p).playing = true;
    ui.advance(0.25);
    ui.advance(0.5);
    assert_eq!(ui.get::<UiVideo>(p).position, 0.5);
    assert_eq!(shown(&mut ui, p), frame(6));

    // Seeking back while paused shows the frame there.
    ui.get_mut::<UiVideo>(p).paused = true;
    ui.get_mut::<UiVideo>(p).position = 0.1;
    ui.step();
    assert_eq!(shown(&mut ui, p), frame(1));

    // Double speed skips frames; looping starts over at the first.
    let v = ui.get_mut::<UiVideo>(p);
    (v.paused, v.speed_scale, v.looping, v.position) = (false, 2.0, true, 2.0);
    ui.advance(0.1);
    ui.advance(0.4);
    assert_eq!(ui.get::<UiVideo>(p).position, 2.8);
    assert_eq!(shown(&mut ui, p), frame(33));
    ui.advance(0.2);
    assert_eq!(ui.get::<UiVideo>(p).position, 0.0, "looped");
    assert_eq!(shown(&mut ui, p), frame(0));
}

#[test]
fn a_player_playing_from_its_first_frame_hands_on_its_audio_in_order() {
    let mut ui = app();
    let s = stream(&mut ui, file());
    let p = player(&mut ui, s);
    ui.get_mut::<UiVideo>(p).playing = true;
    ui.step();
    let pcm = ui.registry().register_blob(PCM_BLOB);
    let mut heard: Vec<i16> = Vec::new();
    for _ in 0..10 {
        ui.advance(0.05);
        let a = ui.get::<VideoAudio>(p);
        assert_eq!((a.sample_rate, a.channels), (11025, 1));
        assert_eq!(a.start, heard.len() as u64, "chunks follow one another");
        let bytes = ui.registry().blob(p, pcm).unwrap();
        heard.extend(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| i16::from_le_bytes(b)),
        );
    }
    let to = (ui.get::<UiVideo>(p).position * 11025.0).floor() as u64;
    assert_eq!(heard.len() as u64, to);
    let audio = Media::parse(&file()).unwrap().audio.unwrap();
    assert_eq!(heard, AudioCursor::new(audio).read(0, to));

    ui.get_mut::<UiVideo>(p).paused = true;
    ui.advance(0.05);
    assert_eq!(
        ui.registry().blob(p, pcm),
        Some(&[][..]),
        "nothing while paused"
    );

    // Played to the end, the last chunk reaches the last sample.
    let v = ui.get_mut::<UiVideo>(p);
    (v.paused, v.position) = (false, 2.9);
    let mut end = 0;
    for _ in 0..4 {
        ui.advance(0.05);
        let len = ui.registry().blob(p, pcm).unwrap().len() as u64 / 2;
        if len > 0 {
            end = ui.get::<VideoAudio>(p).start + len;
        }
    }
    assert!(!ui.get::<UiVideo>(p).playing, "finished");
    assert_eq!(end, 33075);
}

#[test]
fn a_player_leaving_the_stream_loses_its_texture() {
    let mut ui = app();
    let s = stream(&mut ui, file());
    let p = player(&mut ui, s);
    ui.step();
    let t = ui.get::<UiVideo>(p).texture.unwrap();
    ui.get_mut::<UiVideo>(p).stream = None;
    ui.step();
    assert_eq!(ui.get::<UiVideo>(p).texture, None);
    assert!(!ui.registry().contains(t));
}

fn bare() -> App {
    let mut app = App::new();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(VideoModule).unwrap();
    app
}

#[test]
fn the_video_module_keeps_the_module_contract_and_documents_everything() {
    luna_app::testing::check_module(bare, VIDEO).unwrap();
    luna_app::testing::check_docs(bare, VIDEO).unwrap();
}
