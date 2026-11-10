//! The `luna.video` module: Ogg streams as video player streams. A stream entity holds the file
//! in blob [`OGG_BLOB`]; the module writes its `UiVideoStream` and [`VideoStream`], gives each
//! player of it a texture showing the frame at the player's position, and hands the audio the
//! player covered each frame to an audio module as PCM in blob [`PCM_BLOB`].

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{ChangeCursor, Entity, QueryState, Stage, SystemDesc, World, component};
use luna_ui::draw::{PIXELS_BLOB, UiTexture, spawn_texture};
use luna_ui::{UI, UiVideo, UiVideoStream};

use crate::media::{AudioCursor, Media, VideoTrack};

/// Name of the video module.
pub const VIDEO: &str = "luna.video";
/// Blob of a stream entity: the Ogg file (Theora video, Vorbis audio, or both).
pub const OGG_BLOB: &str = "luna-video::ogg";
/// Blob of a player: interleaved 16-bit PCM of the audio it played this frame.
pub const PCM_BLOB: &str = "luna-video::pcm";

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
            .docs_dir("crates/luna-video/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![(
            "crates/luna-video/docs/video.luna",
            include_str!("../docs/video.luna"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let players = Arc::new(Mutex::new(Players::new(ctx.world())));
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

/// The module's cache: parsed streams and each player's decoders, rebuilt from the World.
struct Players {
    started: bool,
    /// Streams read again since the players were last brought up to date.
    changed: BTreeSet<Entity>,
    ogg_log: ChangeCursor,
    video_log: ChangeCursor,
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
    fn new(world: &mut World) -> Players {
        world.register::<VideoStream>();
        world.register::<VideoAudio>();
        let ogg = world.register_blob(OGG_BLOB);
        world.register_blob(PCM_BLOB);
        let video = world.register::<UiVideo>();
        Players {
            started: false,
            changed: BTreeSet::new(),
            ogg_log: world.track_blob_changes(ogg),
            video_log: world.track_changes(video),
            streams: HashMap::new(),
            players: HashMap::new(),
            all_players: world.query(),
            all_streams: world.query(),
        }
    }

    fn streams(&mut self, world: &mut World) {
        let ogg = world.register_blob(OGG_BLOB);
        let read = match world.read_changes(&mut self.ogg_log) {
            Some(c) if self.started => c.to_vec(),
            _ => {
                let mut all = vec![];
                self.all_streams.for_each(world, |(e, _)| all.push(e));
                all
            }
        };
        for s in read {
            if self.parse(world, s, ogg) {
                self.changed.insert(s);
            }
        }
    }

    fn players(&mut self, world: &mut World) {
        let fresh = !std::mem::replace(&mut self.started, true);
        let changed = std::mem::take(&mut self.changed);
        let mut visit: BTreeSet<Entity> = match world.read_changes(&mut self.video_log) {
            Some(c) if !fresh && changed.is_empty() => c.iter().copied().collect(),
            _ => {
                let mut all = BTreeSet::new();
                self.all_players.for_each(world, |(e, _)| {
                    all.insert(e);
                });
                all
            }
        };
        visit.extend(self.players.keys().filter(|e| !world.contains(**e)));
        for p in visit {
            self.play(world, p, &changed);
        }
    }

    /// Reads stream `s`'s file again; false when nothing changed for it.
    fn parse(&mut self, world: &mut World, s: Entity, ogg: luna_ecs::BlobId) -> bool {
        let Some(bytes) = world.blob(s, ogg) else {
            return self.streams.remove(&s).is_some();
        };
        let (info, length, fps) = match Media::parse(bytes) {
            Ok(m) => {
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
                self.streams.insert(s, Arc::new(m));
                (info, length, fps as f32)
            }
            Err(e) => {
                log::warn!("video stream {s:?} does not decode: {e}");
                self.streams.remove(&s);
                let failed = VideoStream {
                    failed: true,
                    ..VideoStream::default()
                };
                (failed, 0.0, 0.0)
            }
        };
        world.insert(s, (info, UiVideoStream { length, fps }));
        true
    }

    /// Brings player `p` up to date: its texture shows the frame at its position, and its PCM
    /// blob holds the audio since the last frame.
    fn play(&mut self, world: &mut World, p: Entity, changed: &BTreeSet<Entity>) {
        let v = world.get::<UiVideo>(p).copied();
        let media = v
            .and_then(|v| v.stream)
            .and_then(|s| Some((s, self.streams.get(&s)?.clone())));
        let (Some(v), Some((s, media))) = (v, media) else {
            if let Some(old) = self.players.remove(&p) {
                drop_player(world, p, old);
            }
            return;
        };
        if self
            .players
            .get(&p)
            .is_some_and(|pl| pl.stream != s || changed.contains(&s))
        {
            let old = self.players.remove(&p).unwrap();
            drop_player(world, p, old);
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
                        world
                            .get::<UiTexture>(t)
                            .is_some_and(|x| (x.width, x.height) == (w, h))
                    })
                    .unwrap_or_else(|| spawn_texture(world, w, h, vec![0; (w * h * 4) as usize]))
            });
            let frame = (v.position * track.fps()).floor().max(0.0) as usize;
            let frame = frame.min(track.frames().saturating_sub(1));
            if pl.shown != Some(frame)
                && let Some(rgba) = pl.frames.as_mut().and_then(|f| f.get(frame))
            {
                let pixels = world.register_blob(PIXELS_BLOB);
                world.set_blob(t, pixels, rgba);
                pl.shown = Some(frame);
            }
            if v.texture != Some(t) {
                world.get_mut::<UiVideo>(p).unwrap().texture = Some(t);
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
                let blob = world.register_blob(PCM_BLOB);
                let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
                world.set_blob(p, blob, bytes);
                let audio = VideoAudio {
                    start: from,
                    sample_rate: track.rate,
                    channels: track.channels,
                };
                world.insert(p, (audio,));
            }
        }
    }
}

/// Forgets player `p`: despawns the texture it was given and clears its PCM.
fn drop_player(world: &mut World, p: Entity, old: Player) {
    if let Some(t) = old.texture {
        world.despawn(t);
        if let Some(v) = world.get_mut::<UiVideo>(p).filter(|v| v.texture == Some(t)) {
            v.texture = None;
        }
    }
    if old.pcm {
        let blob = world.register_blob(PCM_BLOB);
        world.remove_blob(p, blob);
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
