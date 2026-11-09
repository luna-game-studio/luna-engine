//! An Ogg file's Theora and Vorbis tracks, and cursors that decode them at any frame or sample.

use std::sync::Arc;

use lewton::audio::{PreviousWindowRight, read_audio_packet_generic};
use lewton::header::{IdentHeader, SetupHeader, read_header_ident, read_header_setup};
use lewton::samples::InterleavedSamples;

use crate::ogg;
use crate::theora::{Decoder, Error, Info};

/// The first Theora and first Vorbis stream of an Ogg file.
pub struct Media {
    pub video: Option<Arc<VideoTrack>>,
    pub audio: Option<Arc<AudioTrack>>,
}

/// A Theora stream: its headers and one packet per frame.
pub struct VideoTrack {
    pub info: Info,
    headers: [Vec<u8>; 3],
    pub packets: Vec<Vec<u8>>,
}

/// A Vorbis stream: its headers, packets, and the packets that end a page with the sample their
/// output ends at (the page's granule position).
pub struct AudioTrack {
    pub rate: u32,
    pub channels: u32,
    /// Samples per channel.
    pub length: u64,
    ident: IdentHeader,
    setup: SetupHeader,
    packets: Vec<Vec<u8>>,
    anchors: Vec<(usize, u64)>,
}

impl Media {
    /// Reads an Ogg file. Streams other than Theora and Vorbis are ignored; a file with
    /// neither, or whose Theora or Vorbis headers are bad, is an error.
    pub fn parse(bytes: &[u8]) -> Result<Media, Error> {
        let mut m = Media {
            video: None,
            audio: None,
        };
        for mut s in ogg::demux(bytes) {
            let first = s.packets.first().map_or(&[][..], |p| &p[..]);
            if first.starts_with(b"\x80theora") && m.video.is_none() && s.packets.len() >= 3 {
                let packets = s.packets.split_off(3);
                let headers: [Vec<u8>; 3] = s.packets.try_into().unwrap();
                // Frame buffers wait for the first decode.
                let info = Decoder::check(&headers[0], &headers[1], &headers[2])?;
                m.video = Some(Arc::new(VideoTrack {
                    info,
                    headers,
                    packets,
                }));
            } else if first.starts_with(b"\x01vorbis") && m.audio.is_none() && s.packets.len() >= 3
            {
                m.audio = Some(Arc::new(AudioTrack::new(s)?));
            }
        }
        if m.video.is_none() && m.audio.is_none() {
            return Err(Error("no Theora or Vorbis stream"));
        }
        Ok(m)
    }
}

impl VideoTrack {
    pub fn frames(&self) -> usize {
        self.packets.len()
    }

    pub fn fps(&self) -> f64 {
        self.info.fps_num as f64 / self.info.fps_den as f64
    }

    /// The last key frame at or before `frame`.
    fn keyframe(&self, frame: usize) -> Option<usize> {
        (0..=frame)
            .rev()
            .find(|&f| Decoder::is_keyframe(&self.packets[f]))
    }
}

impl AudioTrack {
    fn new(s: ogg::Stream) -> Result<AudioTrack, Error> {
        let bad = |_| Error("bad Vorbis headers");
        let ident = read_header_ident(&s.packets[0]).map_err(bad)?;
        if ident.audio_channels == 0 || ident.audio_sample_rate == 0 {
            return Err(Error("bad Vorbis headers"));
        }
        let setup = read_header_setup(
            &s.packets[2],
            ident.audio_channels,
            (ident.blocksize_0, ident.blocksize_1),
        )
        .map_err(bad)?;
        let packets = s.packets[3..].to_vec();
        let anchors: Vec<(usize, u64)> = (s.granules[3..].iter().enumerate())
            .filter(|&(_, &g)| g >= 0)
            .map(|(i, &g)| (i, g as u64))
            .collect();
        // The last page's granule position is the length; it trims the final packet.
        let length = anchors.last().map_or(0, |a| a.1);
        Ok(AudioTrack {
            rate: ident.audio_sample_rate,
            channels: ident.audio_channels as u32,
            length,
            ident,
            setup,
            packets,
            anchors,
        })
    }
}

/// Decodes a video track at any frame: forward from where it is, or from the key frame at or
/// before the target when that is closer or the target is behind.
pub struct VideoCursor {
    track: Arc<VideoTrack>,
    decoder: Decoder,
    /// The next packet to decode.
    next: usize,
}

impl VideoCursor {
    pub fn new(track: Arc<VideoTrack>) -> Result<VideoCursor, Error> {
        let [a, b, c] = &track.headers;
        let decoder = Decoder::new(a, b, c)?;
        Ok(VideoCursor {
            track,
            decoder,
            next: 0,
        })
    }

    /// Decodes frame `frame` (clamped to the last) and returns the decoder holding it.
    pub fn seek(&mut self, frame: usize) -> Result<&Decoder, Error> {
        let n = self.track.frames();
        if n == 0 {
            return Err(Error("no frames"));
        }
        let frame = frame.min(n - 1);
        if self.next != frame + 1 {
            let key = self
                .track
                .keyframe(frame)
                .ok_or(Error("no key frame before the frame"))?;
            if frame < self.next || key >= self.next {
                self.next = key;
            }
            for f in self.next..=frame {
                // A packet that does not decode leaves the frame before it.
                let _ = self.decoder.decode(&self.track.packets[f]);
            }
            self.next = frame + 1;
        }
        Ok(&self.decoder)
    }
}

/// Decodes an audio track at any sample: forward from where it is, or from the last page boundary
/// before the target.
pub struct AudioCursor {
    track: Arc<AudioTrack>,
    pwr: PreviousWindowRight,
    next: usize,
    /// Decoded interleaved samples from sample `start`.
    buf: Vec<i16>,
    start: u64,
}

impl AudioCursor {
    pub fn new(track: Arc<AudioTrack>) -> AudioCursor {
        AudioCursor {
            track,
            pwr: PreviousWindowRight::new(),
            next: 0,
            buf: Vec::new(),
            start: u64::MAX,
        }
    }

    /// Interleaved samples `from..to` (per channel, clamped to the track's length).
    pub fn read(&mut self, from: u64, to: u64) -> Vec<i16> {
        let t = self.track.clone();
        let ch = t.channels as u64;
        let to = to.min(t.length);
        if from >= to {
            return Vec::new();
        }
        let have = self.buf.len() as u64 / ch;
        if !(self.start <= from && from <= self.start + have) {
            // From the last page boundary at or before `from`, primed by the packet ending there.
            let a = t.anchors.partition_point(|&(_, end)| end <= from);
            let (prime, start) = a.checked_sub(1).map_or((0, 0), |a| t.anchors[a]);
            self.pwr = PreviousWindowRight::new();
            self.decode(prime);
            self.next = prime + 1;
            self.buf.clear();
            self.start = start;
        }
        while self.start + self.buf.len() as u64 / ch < to && self.next < t.packets.len() {
            let samples = self.decode(self.next);
            self.buf.extend(samples);
            self.next += 1;
        }
        let skip = ((from - self.start) * ch) as usize;
        self.buf.drain(..skip.min(self.buf.len()));
        self.start = from;
        let take = (((to - from) * ch) as usize).min(self.buf.len());
        let out: Vec<i16> = self.buf.drain(..take).collect();
        self.start += out.len() as u64 / ch;
        out
    }

    fn decode(&mut self, packet: usize) -> Vec<i16> {
        let t = &self.track;
        read_audio_packet_generic::<InterleavedSamples<i16>>(
            &t.ident,
            &t.setup,
            &t.packets[packet],
            &mut self.pwr,
        )
        .map_or_else(|_| Vec::new(), |s| s.samples)
    }
}
