//! The `luna.video` module and its pure-Rust decoders: Ogg demuxing, Theora video decoded
//! bit-exact and Vorbis audio, and a video control for the UI.

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

pub mod media;
pub mod module;
pub mod ogg;
mod player;
pub mod theora;

pub use media::{AudioCursor, AudioTrack, Media, VideoCursor, VideoTrack};
pub use module::{OGG_BLOB, PCM_BLOB, VIDEO, VideoAudio, VideoModule, VideoStream};
pub use player::{FRAMES_BLOB, UiVideo, UiVideoStream};
pub use theora::{Decoder, Error, Info};
