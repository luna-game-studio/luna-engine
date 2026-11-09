//! The sample file with a forged Theora identification header.

/// The Ogg checksum, bit by bit.
fn ogg_crc(page: &[u8]) -> u32 {
    let mut c = 0u32;
    for &b in page {
        c ^= (b as u32) << 24;
        for _ in 0..8 {
            c = if c & 0x8000_0000 != 0 {
                (c << 1) ^ 0x04c1_1db7
            } else {
                c << 1
            };
        }
    }
    c
}

/// The 56 KB sample file with its Theora identification header declaring a `w` × `h` frame and
/// picture, its page checksum fixed.
pub fn declaring(w: u32, h: u32) -> Vec<u8> {
    let mut f = include_bytes!("../data/a420.ogv").to_vec();
    assert_eq!(
        (&f[..4], f[26], f[27], &f[29..35]),
        (&b"OggS"[..], 1, 42, &b"theora"[..])
    );
    f[38..40].copy_from_slice(&((w / 16) as u16).to_be_bytes());
    f[40..42].copy_from_slice(&((h / 16) as u16).to_be_bytes());
    f[42..45].copy_from_slice(&w.to_be_bytes()[1..]);
    f[45..48].copy_from_slice(&h.to_be_bytes()[1..]);
    f[48..50].fill(0);
    f[22..26].fill(0);
    let crc = ogg_crc(&f[..70]);
    f[22..26].copy_from_slice(&crc.to_le_bytes());
    f
}
