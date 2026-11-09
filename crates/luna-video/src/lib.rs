//! Ogg Theora video and Vorbis audio decoding in pure Rust.

pub mod media;
pub mod ogg;
pub mod theora;

pub use media::{AudioCursor, AudioTrack, Media, VideoCursor, VideoTrack};
pub use theora::{Decoder, Error, Info};
