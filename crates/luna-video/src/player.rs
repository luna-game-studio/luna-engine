//! Video player (`video_player`, Godot's `VideoStreamPlayer`): shows the frame of a stream
//! entity at its playback position and advances the position while playing.
//!
//! Playback is data: writing `playing` true plays (from `position`; the frame it starts on does
//! not advance), false stops where it is (Godot's `stop` also rewinds: write `position` 0 too),
//! writing `position` seeks. At the end of the stream the player stops and emits `finished`, or
//! with `looping` starts over silently. A player that leaves its tree stops and rewinds; one
//! that enters a tree with `autoplay` and a stream plays.
//!
//! The built-in source is an image sequence: a stream entity with `UiVideoStream` and the blob
//! [`FRAMES_BLOB`]; `luna.video` writes its `length` and the frame each player shows. Decoders
//! (other modules) write `length` and fill the player's `texture` themselves.

use luna_ecs::{Component, Entity, Registry, component};

use luna_ui::a11y::A11Y_VALUE;
use luna_ui::events::{CAUSE_API, emit, event};
use luna_ui::widgets::visuals::{
    EXPAND_IGNORE_SIZE, EXPAND_KEEP_SIZE, STRETCH_KEEP, STRETCH_SCALE,
};
use luna_ui::{UiA11y, UiRoot, UiTextureRect, tree};

/// Blob of an image-sequence stream: its frames, texture entities as little-endian `u64`
/// entity bits.
pub const FRAMES_BLOB: &str = "luna-ui::frames";

component! {
    /// A video stream `length` seconds long. With the blob [`FRAMES_BLOB`] it is an image
    /// sequence of `fps` frames a second, whose `length` `luna.video` writes.
    #[derive(Default)]
    pub struct UiVideoStream { pub length: f64, pub fps: f32 }
    name: "luna-ui::UiVideoStream"
}

component! {
    /// A video player (Godot's `VideoStreamPlayer`): plays `stream` and shows its frame
    /// `texture` at `position` (seconds), at its texture's size or, with `expand`, over the
    /// whole node; without `expand` the texture's size is the node's minimum. `speed_scale`
    /// scales the advance. `volume_db`, `audio_track`, `buffering_msec` and `bus` (a symbol)
    /// are stored for an audio module. `luna.video` writes `texture` for image sequences and
    /// `in_tree`, `ran` and `at` (its playback state).
    pub struct UiVideo {
        pub stream: Option<Entity>,
        pub texture: Option<Entity>,
        pub position: f64,
        pub at: f64,
        pub speed_scale: f32,
        pub volume_db: f32,
        pub buffering_msec: i32,
        pub audio_track: i32,
        pub bus: u32,
        pub playing: bool,
        pub paused: bool,
        pub autoplay: bool,
        pub expand: bool,
        pub looping: bool,
        pub in_tree: bool,
        pub ran: bool,
    }
    name: "luna-ui::UiVideo"
}

pub(super) fn register(registry: &mut Registry) {
    registry.register::<UiVideo>();
    registry.register::<UiVideoStream>();
    registry.register_blob(FRAMES_BLOB);
    luna_scene::entity_blob(registry, FRAMES_BLOB, 8, 0);
    let bus = registry.intern("Master").0;
    let role = registry.intern("video").0;
    if let Some(e) = luna_ui::define_kind(registry, "video_player", "VideoStreamPlayer") {
        let v = UiVideo {
            stream: None,
            texture: None,
            position: 0.0,
            at: 0.0,
            speed_scale: 1.0,
            volume_db: 0.0,
            buffering_msec: 500,
            audio_track: 0,
            bus,
            playing: false,
            paused: false,
            autoplay: false,
            expand: false,
            looping: false,
            in_tree: false,
            ran: false,
        };
        let a11y = UiA11y {
            role,
            ..UiA11y::default()
        };
        let visual = UiTextureRect {
            stretch_mode: STRETCH_KEEP,
            ..UiTextureRect::default()
        };
        registry.insert(e, (v, a11y, visual));
    }
}

/// The frames of image-sequence stream `s`.
fn frames(registry: &Registry, s: Entity) -> Option<Vec<Entity>> {
    let blob = registry.blob(s, registry.blob_id(FRAMES_BLOB)?)?;
    let (bits, _) = blob.as_chunks::<8>();
    let bits = bits.iter().map(|&b| u64::from_le_bytes(b));
    Some(bits.filter_map(Entity::from_bits).collect())
}

fn delta(registry: &Registry) -> f64 {
    let core = registry.find_singleton(luna_ecs::CORE);
    core.and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.delta)
}

fn in_tree(registry: &Registry, mut e: Entity) -> bool {
    while let Some(p) = tree::parent(registry, e) {
        e = p;
    }
    registry.get::<UiRoot>(e).is_some()
}

fn all<T: Component>(registry: &mut Registry) -> Vec<(Entity, T)> {
    let mut query = registry.query::<(Entity, &T)>();
    let mut data = Vec::new();
    query.for_each(registry, |(e, v)| data.push((e, *v)));
    data
}

/// Updates sequence lengths and playback positions before the frame decoders run.
pub(super) fn advance(registry: &mut Registry) {
    for (s, st) in all::<UiVideoStream>(registry) {
        if let Some(f) = frames(registry, s) {
            let length = if st.fps > 0.0 {
                f.len() as f64 / st.fps as f64
            } else {
                0.0
            };
            if st.length != length {
                registry.get_mut::<UiVideoStream>(s).unwrap().length = length;
            }
        }
    }
    let dt = delta(registry);
    for (e, v) in all::<UiVideo>(registry) {
        let mut n = v;
        n.in_tree = in_tree(registry, e);
        if n.in_tree && !v.in_tree && v.autoplay && v.stream.is_some() {
            n.playing = true;
        }
        if !n.in_tree && v.in_tree {
            (n.playing, n.position) = (false, 0.0);
        }
        let stream = v
            .stream
            .and_then(|s| registry.get::<UiVideoStream>(s).copied());
        let mut finished = false;
        match stream {
            Some(st) if n.playing && n.in_tree && !n.paused => {
                // The frame playback starts or seeks on does not advance.
                if v.ran && n.position == v.at {
                    n.position += dt * n.speed_scale.max(0.0) as f64;
                }
                n.ran = true;
                if n.position >= st.length {
                    if n.looping {
                        (n.position, n.ran) = (0.0, false);
                    } else {
                        (n.position, n.playing, n.ran) = (st.length, false, false);
                        finished = true;
                    }
                }
            }
            _ if !n.paused => n.ran = false,
            _ => {}
        }
        n.at = n.position;
        if let (Some(s), Some(st)) = (v.stream, stream)
            && let Some(f) = frames(registry, s).filter(|f| !f.is_empty())
        {
            let i = (n.position * st.fps as f64).floor().max(0.0) as usize;
            n.texture = Some(f[i.min(f.len() - 1)]);
        }
        if n != v {
            registry.insert(e, (n,));
        }
        if finished {
            let ev = event(registry, "finished", CAUSE_API, e);
            emit(registry, ev, &[]);
        }
    }
}

/// Publishes the decoded frame and spoken playback state before layout reads them.
pub(super) fn display(registry: &mut Registry) {
    let value = registry.register_blob(A11Y_VALUE);
    for (e, v) in all::<UiVideo>(registry) {
        let (expand_mode, stretch_mode) = if v.expand {
            (EXPAND_IGNORE_SIZE, STRETCH_SCALE)
        } else {
            (EXPAND_KEEP_SIZE, STRETCH_KEEP)
        };
        let visual = UiTextureRect {
            texture: v.texture,
            expand_mode,
            stretch_mode,
            ..UiTextureRect::default()
        };
        if registry.get::<UiTextureRect>(e) != Some(&visual) {
            registry.insert(e, (visual,));
        }
        let (key, english) = match (v.playing, v.paused) {
            (_, true) => ("video.a11y.paused", "paused"),
            (true, false) => ("video.a11y.playing", "playing"),
            (false, false) => ("video.a11y.stopped", "stopped"),
        };
        let translated = luna_i18n::text(registry, key, luna_i18n::Args::default());
        let text = if translated == key {
            english
        } else {
            &translated
        };
        if registry.blob(e, value) != Some(text.as_bytes()) {
            registry.set_blob(e, value, text.as_bytes().to_vec());
        }
    }
}
