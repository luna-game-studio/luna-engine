//! The video player over an image-sequence stream: Godot's defaults, the frame shown as the
//! position advances, the minimum size, the end of the stream and autoplay.

use luna_ecs::Entity;
use luna_ui::draw::spawn_texture;
use luna_ui::testing::UiTestApp;
use luna_ui::*;
use luna_video::{FRAMES_BLOB, UiVideo, UiVideoStream, VideoModule};

fn app() -> UiTestApp {
    let mut ui = UiTestApp::new();
    ui.app.add_module(VideoModule).unwrap();
    ui
}

/// A stream of `n` frames at `fps`, frame `i` being `10 + i` texels wide and 8 high.
fn stream(ui: &mut UiTestApp, n: u32, fps: f32) -> (Entity, Vec<Entity>) {
    let frames: Vec<Entity> = (0..n)
        .map(|i| {
            spawn_texture(
                ui.registry(),
                10 + i,
                8,
                vec![255; ((10 + i) * 8 * 4) as usize],
            )
        })
        .collect();
    let s = ui.registry().spawn((UiVideoStream { length: 0.0, fps },));
    let bits: Vec<u8> = frames
        .iter()
        .flat_map(|f| f.to_bits().to_le_bytes())
        .collect();
    let blob = ui.registry().register_blob(FRAMES_BLOB);
    ui.registry().set_blob(s, blob, bits);
    (s, frames)
}

fn player(ui: &mut UiTestApp, stream: Entity) -> Entity {
    let screen = ui.root;
    let p = ui.spawn("video_player", screen);
    ui.get_mut::<UiVideo>(p).stream = Some(stream);
    p
}

fn finished(ui: &mut UiTestApp) -> usize {
    ui.take(&["finished"]).len()
}

#[test]
fn a_player_starts_with_godots_defaults() {
    let mut ui = app();
    let screen = ui.root;
    let p = ui.spawn("video_player", screen);
    let v = ui.get::<UiVideo>(p);
    assert_eq!(
        (v.speed_scale, v.volume_db, v.buffering_msec, v.audio_track),
        (1.0, 0.0, 500, 0)
    );
    assert_eq!(
        ui.registry().symbol_name(luna_ecs::Symbol(v.bus)),
        Some("Master")
    );
    assert!(!v.playing && !v.paused && !v.autoplay && !v.expand && !v.looping);
    ui.step();
    assert_eq!(ui.size(p), [0.0, 0.0], "nothing to show");
}

#[test]
fn playing_shows_the_frame_at_the_position_and_sizes_the_node_to_it() {
    let mut ui = app();
    let (s, frames) = stream(&mut ui, 4, 10.0);
    let p = player(&mut ui, s);
    ui.step();
    assert_eq!(ui.get::<UiVideoStream>(s).length, 0.4);
    assert_eq!(ui.get::<UiVideo>(p).texture, Some(frames[0]));
    assert_eq!(ui.size(p), [10.0, 8.0]);

    ui.get_mut::<UiVideo>(p).playing = true;
    ui.advance(0.25);
    assert_eq!(
        ui.get::<UiVideo>(p).position,
        0.0,
        "the first frame does not advance"
    );
    ui.advance(0.25);
    assert_eq!(ui.get::<UiVideo>(p).position, 0.25);
    assert_eq!(ui.get::<UiVideo>(p).texture, Some(frames[2]));
    assert_eq!(ui.size(p), [12.0, 8.0]);

    ui.get_mut::<UiVideo>(p).expand = true;
    ui.get_mut::<UiVideo>(p).paused = true;
    ui.advance(0.1);
    assert_eq!(ui.get::<UiVideo>(p).position, 0.25, "paused");
    assert_eq!(
        ui.get::<UiMeasure>(p).min,
        [0.0, 0.0],
        "expand drops the minimum"
    );
}

#[test]
fn the_end_of_the_stream_stops_with_finished_unless_it_loops() {
    let mut ui = app();
    let (s, frames) = stream(&mut ui, 4, 10.0);
    let p = player(&mut ui, s);
    ui.get_mut::<UiVideo>(p).playing = true;
    ui.advance(0.0);
    ui.events();
    ui.advance(0.3);
    assert_eq!(finished(&mut ui), 0);
    ui.advance(0.3);
    let v = ui.get::<UiVideo>(p);
    assert!(!v.playing);
    assert_eq!(v.position, 0.4);
    assert_eq!(v.texture, Some(frames[3]));
    assert_eq!(finished(&mut ui), 1);

    // A seek and a new play start where they are put.
    let v = ui.get_mut::<UiVideo>(p);
    (v.position, v.playing, v.looping) = (0.3, true, true);
    ui.advance(0.2);
    assert_eq!(ui.get::<UiVideo>(p).position, 0.3);
    ui.advance(0.2);
    assert_eq!(ui.get::<UiVideo>(p).position, 0.0, "looped");
    assert!(ui.get::<UiVideo>(p).playing);
    assert_eq!(finished(&mut ui), 0);
}

#[test]
fn autoplay_plays_on_entering_a_tree_and_leaving_it_stops_and_rewinds() {
    let mut ui = app();
    let (s, _) = stream(&mut ui, 4, 10.0);
    let p = spawn(ui.registry(), "video_player", None).unwrap();
    let v = ui.get_mut::<UiVideo>(p);
    (v.stream, v.autoplay) = (Some(s), true);
    ui.step();
    assert!(!ui.get::<UiVideo>(p).playing, "not in a tree");
    let screen = ui.root;
    ui.registry().attach(p, screen, None).unwrap();
    ui.advance(0.1);
    ui.advance(0.1);
    assert!(ui.get::<UiVideo>(p).playing);
    assert!(ui.get::<UiVideo>(p).position > 0.0);
    ui.registry().detach(p).unwrap();
    ui.step();
    let v = ui.get::<UiVideo>(p);
    assert_eq!((v.playing, v.position), (false, 0.0));
}
