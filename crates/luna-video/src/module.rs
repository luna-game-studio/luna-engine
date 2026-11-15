//! The `luna.video` module: Ogg streams as video player streams. A stream entity holds the file
//! in blob [`OGG_BLOB`]; the module writes its `UiVideoStream` and [`VideoStream`], gives each
//! player of it a texture showing the frame at the player's position, and hands the audio the
//! player covered each frame to an audio module as PCM in blob [`PCM_BLOB`]. When `luna.assets`
//! is loaded before it, it imports `.ogv` files as stream entities.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use luna_abi::status;
use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{
    ChangeFeed, ChangeLogKey, Entity, Poll, QueryState, Registry, Stage, SystemDesc, component,
};
use luna_scene::{Import, ImporterName, SOURCE_BLOB, importer_api};
use luna_ui::draw::{PIXELS_BLOB, UiTexture, spawn_texture};
use luna_ui::{UI, UiVideo, UiVideoStream};

use crate::media::{AudioCursor, Media, VideoTrack};

/// Name of the video module.
pub const VIDEO: &str = "luna.video";
/// Blob of a stream entity: the Ogg file (Theora video, Vorbis audio, or both).
pub const OGG_BLOB: &str = "luna-video::ogg";
/// Blob of a player: interleaved 16-bit PCM of the audio it played this frame.
pub const PCM_BLOB: &str = "luna-video::pcm";
/// The `.ogv` importer's table.
pub const OGV_IMPORTER: &str = "luna.video.ogv.v1";
/// Raising it makes the streams the importer imported import again.
pub const OGV_IMPORTER_VERSION: u32 = 1;

component! {
    /// What `luna.video` found in a stream's Ogg file: the picture size and frame count of its
    /// Theora track, the sample rate and channels of its Vorbis track (0 without one), and
    /// `failed` when the file does not decode.
    #[derive(Default)]
    pub struct VideoStream {
        pub width: u32,
        pub height: u32,
        pub frames: u32,
        pub sample_rate: u32,
        pub channels: u32,
        pub failed: bool,
    }
}

component! {
    /// The audio a player covered this frame, in its blob [`PCM_BLOB`]: interleaved 16-bit
    /// samples from sample `start` (per channel) at `sample_rate`. Empty while the player is
    /// stopped or paused; `start` jumps on seeks and loops.
    #[derive(Default)]
    pub struct VideoAudio {
        pub start: u64,
        pub sample_rate: u32,
        pub channels: u32,
    }
}

/// The `luna.video` static module.
pub struct VideoModule;

#[cfg(feature = "module")]
impl Module for VideoModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(VIDEO, env!("CARGO_PKG_VERSION"))
            .requires(UI, "*")
            .contract_components(&["luna-video::VideoStream", "luna-video::VideoAudio"])
            .contract_blobs(&[OGG_BLOB, PCM_BLOB])
            .provides_api(OGV_IMPORTER, 0)
            .docs_dir("crates/luna-video/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        let mut files = luna_app::doc_files!(
            "crates/luna-video/docs/play_ogv.md",
            "crates/luna-video/docs/play_ogv.zh-Hans.md",
        );
        files.push((
            "crates/luna-video/docs/video.luna",
            include_str!("../docs/video.luna"),
        ));
        files
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide_api(include_str!("../api/luna.video.ogv.v1.luna"), import_ogv)?;
        let players = Arc::new(Mutex::new(Players::new(ctx.registry())));
        // Without `luna.assets` there is nothing to import into, so it is no dependency.
        let registry = ctx.registry();
        if let Some(importers) = luna_app::provided_api(registry, importer_api::NAME) {
            let name = ImporterName {
                extension: registry.intern("ogv").0,
                importer: registry.intern(OGV_IMPORTER).0,
                version: OGV_IMPORTER_VERSION,
                settings: u32::MAX,
            };
            importer_api::register(&importers, registry, &name).map_err(|s| {
                ModuleError::Failed(format!("registering the `.ogv` importer: {s}"))
            })?;
        }
        // Streams get their length before the UI advances its players in layout; the frames
        // follow the players' new positions before the UI draws them.
        let streams = SystemDesc {
            exclusive: true,
            before: vec![luna_ui::LAYOUT.into()],
            ..SystemDesc::new("luna.video.streams", Stage::PostUpdate)
        };
        let p = players.clone();
        ctx.system(streams, move |w, _: &mut QueryState<()>| {
            p.lock().unwrap().streams(w)
        })?;
        let play = SystemDesc {
            exclusive: true,
            after: vec![luna_ui::LAYOUT.into()],
            before: vec![luna_ui::DRAW.into()],
            ..SystemDesc::new("luna.video.play", Stage::PostUpdate)
        };
        ctx.system(play, move |w, _: &mut QueryState<()>| {
            players.lock().unwrap().players(w)
        })?;
        Ok(())
    }
}

/// The module's cache: parsed streams and each player's decoders, rebuilt from the Registry.
struct Players {
    /// Streams read again since the players were last brought up to date.
    changed: BTreeSet<Entity>,
    ogg_feed: ChangeFeed,
    video_feed: ChangeFeed,
    streams: HashMap<Entity, Arc<Media>>,
    players: HashMap<Entity, Player>,
    all_players: QueryState<(Entity, &'static UiVideo)>,
    all_streams: QueryState<(Entity, &'static UiVideoStream)>,
}

struct Player {
    stream: Entity,
    texture: Option<Entity>,
    frames: Option<Frames>,
    shown: Option<usize>,
    audio: Option<AudioCursor>,
    /// The sample the last PCM handed on ended at, while playing.
    heard: Option<u64>,
    pcm: bool,
}

impl Players {
    fn new(registry: &mut Registry) -> Players {
        registry.register::<VideoStream>();
        registry.register::<VideoAudio>();
        registry.register_blob(OGG_BLOB);
        registry.register_blob(PCM_BLOB);
        registry.register::<UiVideo>();
        Players {
            changed: BTreeSet::new(),
            ogg_feed: ChangeFeed::default(),
            video_feed: ChangeFeed::default(),
            streams: HashMap::new(),
            players: HashMap::new(),
            all_players: registry.query(),
            all_streams: registry.query(),
        }
    }

    fn streams(&mut self, registry: &mut Registry) {
        let read = match self.ogg_feed.poll(registry, |w| {
            vec![ChangeLogKey::Blob(w.register_blob(OGG_BLOB))]
        }) {
            Poll::Changed(c) => c,
            Poll::Nothing => Vec::new(),
            Poll::Missed => {
                let mut all = vec![];
                self.all_streams.for_each(registry, |(e, _)| all.push(e));
                all
            }
        };
        let ogg = registry.register_blob(OGG_BLOB);
        for s in read {
            if self.parse(registry, s, ogg) {
                self.changed.insert(s);
            }
        }
    }

    fn players(&mut self, registry: &mut Registry) {
        let changed = std::mem::take(&mut self.changed);
        let read = self.video_feed.poll(registry, |w| {
            vec![ChangeLogKey::Component(w.register::<UiVideo>())]
        });
        let mut visit: BTreeSet<Entity> = match read {
            Poll::Changed(c) if changed.is_empty() => c.into_iter().collect(),
            Poll::Nothing if changed.is_empty() => BTreeSet::new(),
            _ => {
                let mut all = BTreeSet::new();
                self.all_players.for_each(registry, |(e, _)| {
                    all.insert(e);
                });
                all
            }
        };
        visit.extend(self.players.keys().filter(|e| !registry.contains(**e)));
        for p in visit {
            self.play(registry, p, &changed);
        }
    }

    /// Reads stream `s`'s file again; false when nothing changed for it.
    fn parse(&mut self, registry: &mut Registry, s: Entity, ogg: luna_ecs::BlobId) -> bool {
        let Some(bytes) = registry.blob(s, ogg) else {
            return self.streams.remove(&s).is_some();
        };
        let found = match describe(bytes) {
            Ok((m, info, stream)) => {
                self.streams.insert(s, Arc::new(m));
                (info, stream)
            }
            Err(e) => {
                log::warn!("video stream {s:?} does not decode: {e}");
                self.streams.remove(&s);
                let failed = VideoStream {
                    failed: true,
                    ..VideoStream::default()
                };
                (failed, UiVideoStream::default())
            }
        };
        registry.insert(s, found);
        true
    }
}

/// The parsed Ogg file `bytes`, what it holds and its length and frame rate.
fn describe(bytes: &[u8]) -> Result<(Media, VideoStream, UiVideoStream), String> {
    let m = Media::parse(bytes).map_err(|e| e.to_string())?;
    let mut info = VideoStream::default();
    let (mut length, mut fps) = (0.0, 0.0);
    if let Some(v) = &m.video {
        (info.width, info.height) = (v.info.pic_width, v.info.pic_height);
        info.frames = v.frames() as u32;
        fps = v.fps();
        length = v.frames() as f64 / fps;
    }
    if let Some(a) = &m.audio {
        (info.sample_rate, info.channels) = (a.rate, a.channels);
        if m.video.is_none() {
            length = a.length as f64 / a.rate as f64;
        }
    }
    let fps = fps as f32;
    Ok((m, info, UiVideoStream { length, fps }))
}

/// `luna.video.ogv` `import`: the Ogg file in blob `luna-scene::source` of `source` becomes
/// the stream `asset`, with its blob [`OGG_BLOB`], [`VideoStream`] and `UiVideoStream`.
fn import_ogv(call: &mut ApiCall) -> i32 {
    let Ok(Import {
        asset: Some(asset),
        source: Some(source),
        ..
    }) = call.input::<Import>()
    else {
        return status::INVALID;
    };
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let blob = w.register_blob(SOURCE_BLOB);
    let Some(bytes) = w.blob(source, blob).map(<[u8]>::to_vec) else {
        return status::NOT_FOUND;
    };
    let Ok((_, info, stream)) = describe(&bytes) else {
        return status::INVALID;
    };
    let ogg = w.register_blob(OGG_BLOB);
    w.insert(asset, (info, stream));
    w.set_blob(asset, ogg, bytes);
    status::OK
}

impl Players {
    /// Brings player `p` up to date: its texture shows the frame at its position, and its PCM
    /// blob holds the audio since the last frame.
    fn play(&mut self, registry: &mut Registry, p: Entity, changed: &BTreeSet<Entity>) {
        let v = registry.get::<UiVideo>(p).copied();
        let media = v
            .and_then(|v| v.stream)
            .and_then(|s| Some((s, self.streams.get(&s)?.clone())));
        let (Some(v), Some((s, media))) = (v, media) else {
            if let Some(old) = self.players.remove(&p) {
                drop_player(registry, p, old);
            }
            return;
        };
        if self
            .players
            .get(&p)
            .is_some_and(|pl| pl.stream != s || changed.contains(&s))
        {
            let old = self.players.remove(&p).unwrap();
            drop_player(registry, p, old);
        }
        let pl = self.players.entry(p).or_insert_with(|| Player {
            stream: s,
            texture: None,
            frames: media.video.clone().map(Frames::new),
            shown: None,
            audio: media.audio.clone().map(AudioCursor::new),
            heard: None,
            pcm: false,
        });
        if let Some(track) = &media.video {
            let (w, h) = (track.info.pic_width, track.info.pic_height);
            let t = *pl.texture.get_or_insert_with(|| {
                // A player whose texture is already a frame of this size kept it over a reload.
                v.texture
                    .filter(|&t| {
                        registry
                            .get::<UiTexture>(t)
                            .is_some_and(|x| (x.width, x.height) == (w, h))
                    })
                    .unwrap_or_else(|| spawn_texture(registry, w, h, vec![0; (w * h * 4) as usize]))
            });
            let frame = (v.position * track.fps()).floor().max(0.0) as usize;
            let frame = frame.min(track.frames().saturating_sub(1));
            if pl.shown != Some(frame)
                && let Some(rgba) = pl.frames.as_mut().and_then(|f| f.get(frame))
            {
                let pixels = registry.register_blob(PIXELS_BLOB);
                registry.set_blob(t, pixels, rgba);
                pl.shown = Some(frame);
            }
            if v.texture != Some(t) {
                registry.get_mut::<UiVideo>(p).unwrap().texture = Some(t);
            }
        }
        if let (Some(track), Some(cursor)) = (&media.audio, pl.audio.as_mut()) {
            let to = (v.position * track.rate as f64).floor().max(0.0) as u64;
            let playing = v.playing && !v.paused && v.in_tree;
            // Playback goes forward from where the last PCM ended (up to the end, on the frame
            // the player stops there); anything else is a seek.
            let from = match pl.heard {
                Some(h) if h <= to && to - h <= track.rate as u64 => h,
                _ => to,
            };
            let pcm = match pl.heard {
                Some(_) => cursor.read(from, to),
                None => vec![],
            };
            pl.heard = playing.then_some(to);
            if !pcm.is_empty() || pl.pcm {
                pl.pcm = !pcm.is_empty();
                let blob = registry.register_blob(PCM_BLOB);
                let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
                registry.set_blob(p, blob, bytes);
                let audio = VideoAudio {
                    start: from,
                    sample_rate: track.rate,
                    channels: track.channels,
                };
                registry.insert(p, (audio,));
            }
        }
    }
}

/// Forgets player `p`: despawns the texture it was given and clears its PCM.
fn drop_player(registry: &mut Registry, p: Entity, old: Player) {
    if let Some(t) = old.texture {
        registry.despawn(t);
        if let Some(v) = registry
            .get_mut::<UiVideo>(p)
            .filter(|v| v.texture == Some(t))
        {
            v.texture = None;
        }
    }
    if old.pcm {
        let blob = registry.register_blob(PCM_BLOB);
        registry.remove_blob(p, blob);
    }
}

/// A player's frames as RGBA8. Natively a thread decodes them: it answers a request and then
/// decodes the next frame while the game runs, so playback mostly finds it ready. In the browser
/// frames decode on the spot.
struct Frames {
    #[cfg(not(target_arch = "wasm32"))]
    worker: (
        std::sync::mpsc::Sender<usize>,
        std::sync::mpsc::Receiver<Vec<u8>>,
    ),
    #[cfg(target_arch = "wasm32")]
    cursor: Option<crate::media::VideoCursor>,
}

impl Frames {
    #[cfg(not(target_arch = "wasm32"))]
    fn new(track: Arc<VideoTrack>) -> Frames {
        let (want_tx, want_rx) = std::sync::mpsc::channel::<usize>();
        let (got_tx, got_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let n = track.frames();
            let Ok(mut cursor) = crate::media::VideoCursor::new(track) else {
                return;
            };
            let mut ahead: Option<(usize, Vec<u8>)> = None;
            while let Ok(want) = want_rx.recv() {
                let rgba = match ahead.take() {
                    Some((f, rgba)) if f == want => rgba,
                    _ => cursor.seek(want).map_or_else(|_| vec![], |d| d.rgba()),
                };
                if got_tx.send(rgba).is_err() {
                    return;
                }
                if want + 1 < n {
                    let next = cursor.seek(want + 1).map_or_else(|_| vec![], |d| d.rgba());
                    ahead = Some((want + 1, next));
                }
            }
        });
        Frames {
            worker: (want_tx, got_rx),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn new(track: Arc<VideoTrack>) -> Frames {
        Frames {
            cursor: crate::media::VideoCursor::new(track).ok(),
        }
    }

    /// Frame `frame`'s pixels; `None` when it does not decode.
    fn get(&mut self, frame: usize) -> Option<Vec<u8>> {
        #[cfg(not(target_arch = "wasm32"))]
        let rgba = {
            self.worker.0.send(frame).ok()?;
            self.worker.1.recv().ok()?
        };
        #[cfg(target_arch = "wasm32")]
        let rgba = self.cursor.as_mut()?.seek(frame).ok()?.rgba();
        (!rgba.is_empty()).then_some(rgba)
    }
}
