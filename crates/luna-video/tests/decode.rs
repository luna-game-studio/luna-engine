//! Decoding the sample files frame-exact against reference decodes. `data/gen.sh` encoded them
//! with libtheora and libvorbis and wrote libavcodec's decode as per-frame Adler-32 checksums of
//! the Y', Cb and Cr planes (`*.framecrc`) and 16-bit PCM (`a420.pcm`).

use luna_video::{AudioCursor, Media, VideoCursor};
use wasm_bindgen_test::wasm_bindgen_test;

/// The sample file and its reference checksums, compiled in so the tests run in wasm32 too.
fn data(name: &str) -> (&'static [u8], &'static str) {
    match name {
        "a420" => (
            include_bytes!("data/a420.ogv"),
            include_str!("data/a420.framecrc"),
        ),
        "a422" => (
            include_bytes!("data/a422.ogv"),
            include_str!("data/a422.framecrc"),
        ),
        _ => (
            include_bytes!("data/a444.ogv"),
            include_str!("data/a444.framecrc"),
        ),
    }
}

fn sample(name: &str) -> Media {
    Media::parse(data(name).0).unwrap()
}

fn reference(name: &str) -> Vec<u32> {
    data(name)
        .1
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| u32::from_str_radix(l.rsplit("0x").next().unwrap(), 16).unwrap())
        .collect()
}

/// Adler-32 seeded with 0, as libavformat's framecrc writes it.
fn adler32(planes: &[Vec<u8>; 3]) -> u32 {
    let (mut a, mut b) = (0u32, 0u32);
    for &byte in planes.iter().flatten() {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn decodes_every_frame_exactly(name: &str) {
    let media = sample(name);
    let track = media.video.unwrap();
    let want = reference(name);
    assert_eq!(track.frames(), want.len());
    let mut cursor = VideoCursor::new(track).unwrap();
    for (f, &crc) in want.iter().enumerate() {
        let got = adler32(&cursor.seek(f).unwrap().planes());
        assert_eq!(got, crc, "{name} frame {f}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn a_420_stream_decodes_every_frame_exactly() {
    decodes_every_frame_exactly("a420");
}

#[wasm_bindgen_test(unsupported = test)]
fn a_422_stream_decodes_every_frame_exactly() {
    decodes_every_frame_exactly("a422");
}

#[wasm_bindgen_test(unsupported = test)]
fn a_444_stream_decodes_every_frame_exactly() {
    decodes_every_frame_exactly("a444");
}

#[wasm_bindgen_test(unsupported = test)]
fn seeking_backward_and_across_key_frames_shows_the_exact_frame() {
    let track = sample("a420").video.unwrap();
    assert_eq!((track.info.pic_width, track.info.pic_height), (120, 68));
    assert_eq!(track.fps(), 12.0);
    let want = reference("a420");
    let mut cursor = VideoCursor::new(track).unwrap();
    for f in [30, 5, 5, 6, 35, 11, 12, 0, 23, 13, 99] {
        let got = adler32(&cursor.seek(f).unwrap().planes());
        assert_eq!(got, want[f.min(35)], "frame {f}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn rgba_is_the_picture_region_in_video_range_bt601() {
    let track = sample("a420").video.unwrap();
    let mut cursor = VideoCursor::new(track).unwrap();
    let d = cursor.seek(0).unwrap();
    let rgba = d.rgba();
    assert_eq!(rgba.len(), 120 * 68 * 4);
    let [y, cb, cr] = d.planes();
    // Pixel (0, 0) from its samples: R = 1.164 (Y - 16) + 1.596 (Cr - 128), and so on.
    let (l, u, v) = (
        y[0] as f64 - 16.0,
        cb[0] as f64 - 128.0,
        cr[0] as f64 - 128.0,
    );
    let want = [
        1.164 * l + 1.596 * v,
        1.164 * l - 0.392 * u - 0.813 * v,
        1.164 * l + 2.017 * u,
    ];
    for c in 0..3 {
        assert!(
            (rgba[c] as f64 - want[c].clamp(0.0, 255.0)).abs() <= 1.0,
            "{rgba:?} {want:?}"
        );
    }
    assert_eq!(rgba[3], 255);
}

#[wasm_bindgen_test(unsupported = test)]
fn vorbis_decodes_to_the_reference_pcm() {
    let audio = sample("a420").audio.unwrap();
    assert_eq!(
        (audio.rate, audio.channels, audio.length),
        (11025, 1, 33075)
    );
    let bytes = include_bytes!("data/a420.pcm");
    let want: Vec<i16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| i16::from_le_bytes(b))
        .collect();
    let mut cursor = AudioCursor::new(audio);
    let mut got = Vec::new();
    // In uneven slices, as a player reads it frame by frame.
    let mut at = 0;
    while at < 33075 {
        let to = at + 917;
        got.extend(cursor.read(at, to));
        at = to;
    }
    assert_eq!(got.len(), want.len());
    let worst = got
        .iter()
        .zip(&want)
        .map(|(a, b)| (*a as i32 - *b as i32).abs())
        .max();
    assert!(worst <= Some(2), "largest difference {worst:?}");
}

#[wasm_bindgen_test(unsupported = test)]
fn audio_read_after_a_seek_matches_the_straight_decode() {
    let audio = sample("a420").audio.unwrap();
    let mut straight = AudioCursor::new(audio.clone());
    let all = straight.read(0, audio.length);
    let mut cursor = AudioCursor::new(audio);
    for (from, to) in [
        (20000, 20500),
        (1000, 1100),
        (1100, 4000),
        (0, 10),
        (33000, 40000),
    ] {
        let to_clamped = to.min(33075);
        assert_eq!(
            cursor.read(from, to),
            all[from as usize..to_clamped as usize],
            "{from}..{to}"
        );
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn damaged_files_fail_or_decode_without_panicking() {
    let file = data("a420").0;
    let play = |bytes: &[u8]| {
        let Ok(media) = Media::parse(bytes) else {
            return;
        };
        if let Some(video) = media.video {
            let n = video.frames();
            let mut cursor = VideoCursor::new(video).unwrap();
            for f in 0..n {
                let _ = cursor.seek(f).map(|d| d.rgba());
            }
        }
        if let Some(audio) = media.audio {
            AudioCursor::new(audio.clone()).read(0, audio.length);
        }
    };
    for cut in (0..file.len()).step_by(997) {
        play(&file[..cut]);
    }
    // Bytes flipped across the file, a different set each round.
    let mut seed = 0x2545_f491_u32;
    for _ in 0..40 {
        let mut bytes = file.to_vec();
        for _ in 0..20 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let at = seed as usize % bytes.len();
            bytes[at] ^= (seed >> 24) as u8 | 1;
        }
        play(&bytes);
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn a_page_failing_its_checksum_is_skipped() {
    let file = data("a420").0;
    let good = luna_video::ogg::demux(file);
    let pages: Vec<usize> = (0..file.len() - 4)
        .filter(|&i| &file[i..i + 4] == b"OggS")
        .collect();
    let mut bytes = file.to_vec();
    // The last byte of a page in the middle of the file.
    bytes[pages[11] - 1] ^= 0x55;
    let bad = luna_video::ogg::demux(&bytes);
    assert_eq!(bad.len(), good.len());
    let (mut kept, mut all) = (0, 0);
    for (b, g) in bad.iter().zip(&good) {
        // What is left is the good stream with packets missing, never altered ones.
        let mut rest = g.packets.iter();
        for p in &b.packets {
            assert!(rest.any(|q| q == p), "a packet that is not in the file");
        }
        (kept, all) = (kept + b.packets.len(), all + g.packets.len());
    }
    assert!(kept < all, "the page's packets are gone");
}
