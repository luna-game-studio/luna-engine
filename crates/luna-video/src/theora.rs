//! Theora decoding (the Theora I specification, bit-exact): headers, frame decode into three
//! planes, and the picture region as RGBA8.

use std::fmt;

/// Why a stream or packet does not decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub &'static str);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

/// The identification header: coded frame and picture sizes (picture offsets from the top
/// left), frame rate and pixel format (0 4:2:0, 2 4:2:2, 3 4:4:4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub frame_width: u32,
    pub frame_height: u32,
    pub pic_width: u32,
    pub pic_height: u32,
    pub pic_x: u32,
    pub pic_y: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub pixel_format: u8,
    pub keyframe_shift: u8,
}

/// Largest coded frame accepted: 8K UHD in pixels, and no side over 8192. A decoder's buffers
/// and one converted frame grow with it (about 11 bytes a pixel for 4:2:0, 19 for 4:4:4), so a
/// file cannot ask for more than about 640 MB.
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u32 = 7680 * 4320;

/// MSB-first bit reader; reads past the end give zeros.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bits { data, pos: 0 }
    }

    fn bit(&mut self) -> u32 {
        let byte = self.data.get(self.pos >> 3).copied().unwrap_or(0);
        let bit = (byte >> (7 - (self.pos & 7))) & 1;
        self.pos += 1;
        bit as u32
    }

    fn read(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |v, _| (v << 1) | self.bit())
    }

    /// Leading one bits, at most `max`.
    fn ones(&mut self, max: u32) -> u32 {
        let mut n = 0;
        while n < max && self.bit() == 1 {
            n += 1;
        }
        n
    }

    fn past_end(&self) -> bool {
        self.pos > self.data.len() * 8
    }
}

fn ilog(v: u32) -> u32 {
    32 - v.leading_zeros()
}

/// Checks the common header of packet type `kind` and returns a reader after it.
fn header(packet: &[u8], kind: u8) -> Result<Bits<'_>> {
    if packet.len() < 7 || packet[0] != kind || &packet[1..7] != b"theora" {
        return Err(Error("not the expected Theora header"));
    }
    let mut r = Bits::new(packet);
    r.pos = 56;
    Ok(r)
}

impl Info {
    /// Parses the identification header packet.
    pub fn parse(packet: &[u8]) -> Result<Info> {
        let mut r = header(packet, 0x80)?;
        let (vmaj, vmin) = (r.read(8), r.read(8));
        r.read(8);
        if vmaj != 3 || vmin > 2 {
            return Err(Error("unsupported Theora version"));
        }
        let fw = r.read(16) * 16;
        let fh = r.read(16) * 16;
        let (pw, ph, px, py) = (r.read(24), r.read(24), r.read(8), r.read(8));
        let (fps_num, fps_den) = (r.read(32), r.read(32));
        r.read(24 + 24 + 8 + 24 + 6);
        let keyframe_shift = r.read(5) as u8;
        let pixel_format = r.read(2) as u8;
        let reserved = r.read(3);
        if fw == 0 || fh == 0 || fw > MAX_SIDE || fh > MAX_SIDE || fw * fh > MAX_PIXELS {
            return Err(Error("bad frame size"));
        }
        if pw + px > fw || ph + py > fh || fps_num == 0 || fps_den == 0 {
            return Err(Error("bad picture region or frame rate"));
        }
        if pixel_format == 1 || reserved != 0 || r.past_end() {
            return Err(Error("bad identification header"));
        }
        Ok(Info {
            frame_width: fw,
            frame_height: fh,
            pic_width: pw,
            pic_height: ph,
            pic_x: px,
            // The bitstream measures from the bottom.
            pic_y: fh - ph - py,
            fps_num,
            fps_den,
            pixel_format,
            keyframe_shift,
        })
    }

    /// Chroma subsampling shifts (x, y).
    fn chroma_shift(&self) -> (u32, u32) {
        match self.pixel_format {
            0 => (1, 1),
            2 => (1, 0),
            _ => (0, 0),
        }
    }
}

/// A Huffman tree: node children, leaves are `0x8000 | token`.
struct Huff {
    nodes: Vec<[u16; 2]>,
    root: u16,
}

impl Huff {
    fn read(r: &mut Bits) -> Result<Huff> {
        let mut h = Huff {
            nodes: Vec::new(),
            root: 0,
        };
        let mut leaves = 0;
        h.root = h.node(r, 0, &mut leaves)?;
        Ok(h)
    }

    fn node(&mut self, r: &mut Bits, depth: u32, leaves: &mut u32) -> Result<u16> {
        if depth > 32 {
            return Err(Error("Huffman code longer than 32 bits"));
        }
        if r.bit() == 1 {
            *leaves += 1;
            if *leaves > 32 {
                return Err(Error("Huffman table with more than 32 entries"));
            }
            return Ok(0x8000 | r.read(5) as u16);
        }
        let i = self.nodes.len();
        self.nodes.push([0; 2]);
        let zero = self.node(r, depth + 1, leaves)?;
        let one = self.node(r, depth + 1, leaves)?;
        self.nodes[i] = [zero, one];
        Ok(i as u16)
    }

    fn decode(&self, r: &mut Bits) -> u32 {
        let mut n = self.root;
        while n < 0x8000 {
            n = self.nodes[n as usize][r.bit() as usize];
        }
        (n & 0x1f) as u32
    }
}

/// The setup header: loop filter limits, quantization matrices by [qti][pli][qi] in natural
/// order, and the 80 token tables.
struct Setup {
    lflims: [u8; 64],
    qmat: Box<[[[[u16; 64]; 64]; 3]; 2]>,
    huff: Vec<Huff>,
}

impl Setup {
    fn parse(packet: &[u8]) -> Result<Setup> {
        let mut r = header(packet, 0x82)?;
        let mut lflims = [0; 64];
        let nbits = r.read(3);
        for l in &mut lflims {
            *l = r.read(nbits) as u8;
        }
        let nbits = r.read(4) + 1;
        let acscale: Vec<u32> = (0..64).map(|_| r.read(nbits)).collect();
        let nbits = r.read(4) + 1;
        let dcscale: Vec<u32> = (0..64).map(|_| r.read(nbits)).collect();
        let nbms = r.read(9) as usize + 1;
        let bms: Vec<[u8; 64]> = (0..nbms)
            .map(|_| std::array::from_fn(|_| r.read(8) as u8))
            .collect();
        // Quant ranges by (qti, pli): sizes and base matrix indices.
        let mut ranges: Vec<(Vec<u32>, Vec<usize>)> = Vec::with_capacity(6);
        for i in 0..6 {
            let (qti, pli) = (i / 3, i % 3);
            let new = i == 0 || r.bit() == 1;
            if !new {
                let rpqr = qti > 0 && r.bit() == 1;
                let from = if rpqr { pli } else { i - 1 };
                ranges.push(ranges[from].clone());
                continue;
            }
            let bits = ilog(nbms as u32 - 1);
            let (mut sizes, mut bmis) = (vec![], vec![r.read(bits) as usize]);
            let mut qi = 0;
            while qi < 63 {
                let size = r.read(ilog(62 - qi)) + 1;
                qi += size;
                sizes.push(size);
                bmis.push(r.read(bits) as usize);
            }
            if qi > 63 || bmis.iter().any(|&b| b >= nbms) {
                return Err(Error("bad quant ranges"));
            }
            ranges.push((sizes, bmis));
        }
        let mut qmat = Box::new([[[[0u16; 64]; 64]; 3]; 2]);
        for (i, (sizes, bmis)) in ranges.iter().enumerate() {
            let (qti, pli) = (i / 3, i % 3);
            for qi in 0..64u32 {
                let (mut qri, mut start) = (0, 0);
                while start + sizes[qri] < qi {
                    start += sizes[qri];
                    qri += 1;
                }
                let (size, end) = (sizes[qri], start + sizes[qri]);
                for ci in 0..64 {
                    let bm = (2 * (end - qi) * bms[bmis[qri]][ci] as u32
                        + 2 * (qi - start) * bms[bmis[qri + 1]][ci] as u32
                        + size)
                        / (2 * size);
                    let (qmin, scale) = match (ci, qti) {
                        (0, 0) => (16, dcscale[qi as usize]),
                        (0, _) => (32, dcscale[qi as usize]),
                        (_, 0) => (8, acscale[qi as usize]),
                        _ => (16, acscale[qi as usize]),
                    };
                    qmat[qti][pli][qi as usize][ci] =
                        (scale * bm / 100 * 4).clamp(qmin, 4096) as u16;
                }
            }
        }
        let huff = (0..80)
            .map(|_| Huff::read(&mut r))
            .collect::<Result<Vec<_>>>()?;
        if r.past_end() {
            return Err(Error("truncated setup header"));
        }
        Ok(Setup { lflims, qmat, huff })
    }
}

/// Block position within each superblock, by Hilbert order.
const HILBERT: [(u32, u32); 16] = [
    (0, 0),
    (1, 0),
    (1, 1),
    (0, 1),
    (0, 2),
    (0, 3),
    (1, 3),
    (1, 2),
    (2, 2),
    (2, 3),
    (3, 3),
    (3, 2),
    (3, 1),
    (2, 1),
    (2, 0),
    (3, 0),
];

/// Natural index of each zig-zag index.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Mode alphabets of schemes 1 to 6.
const ALPHABETS: [[u8; 8]; 6] = [
    [3, 4, 2, 0, 1, 5, 6, 7],
    [3, 4, 0, 2, 1, 5, 6, 7],
    [3, 2, 4, 0, 1, 5, 6, 7],
    [3, 2, 0, 4, 1, 5, 6, 7],
    [0, 3, 4, 2, 1, 5, 6, 7],
    [0, 5, 3, 4, 2, 1, 6, 7],
];

const INTRA: u8 = 1;
const INTER_MV: u8 = 2;
const INTER_MV_LAST: u8 = 3;
const INTER_MV_LAST2: u8 = 4;
const GOLDEN_MV: u8 = 6;
const INTER_MV_FOUR: u8 = 7;

/// Reference frame of each mode: 0 none, 1 previous, 2 golden.
const REFERENCE: [usize; 8] = [1, 0, 1, 1, 1, 2, 2, 1];

/// DC predictor weights and divisor by which of left, down-left, down and down-right are
/// usable (bit 0 left).
const DC_WEIGHTS: [([i32; 4], i32); 16] = [
    ([0, 0, 0, 0], 1),
    ([1, 0, 0, 0], 1),
    ([0, 1, 0, 0], 1),
    ([1, 0, 0, 0], 1),
    ([0, 0, 1, 0], 1),
    ([1, 0, 1, 0], 2),
    ([0, 0, 1, 0], 1),
    ([29, -26, 29, 0], 32),
    ([0, 0, 0, 1], 1),
    ([75, 0, 0, 53], 128),
    ([0, 1, 0, 1], 2),
    ([75, 0, 0, 53], 128),
    ([0, 0, 1, 0], 1),
    ([75, 0, 0, 53], 128),
    ([0, 3, 10, 3], 16),
    ([29, -26, 29, 0], 32),
];

/// One color plane, rows bottom to top.
#[derive(Clone)]
struct Plane {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

type Frame = [Plane; 3];

/// Where every block is: plane, block column and row, and its macro block, by coded index.
struct Layout {
    /// Blocks per row and column of each plane, and each plane's first coded index.
    planes: [(usize, usize, usize); 3],
    block_plane: Vec<u8>,
    block_xy: Vec<(u32, u32)>,
    block_mb: Vec<u32>,
    /// Coded index by plane and raster position.
    raster: [Vec<u32>; 3],
    /// Superblocks: first coded index and block count.
    superblocks: Vec<(u32, u32)>,
    /// Luma blocks of each macro block in raster order (lower left, lower right, upper left,
    /// upper right), then its chroma blocks: Cb then Cr, each bottom to top in raster order.
    mb_blocks: Vec<Vec<u32>>,
    luma_blocks: usize,
}

impl Layout {
    fn new(info: &Info) -> Layout {
        let (sx, sy) = info.chroma_shift();
        let (bw, bh) = (
            info.frame_width as usize / 8,
            info.frame_height as usize / 8,
        );
        let dims = [(bw, bh), (bw >> sx, bh >> sy), (bw >> sx, bh >> sy)];
        let mut l = Layout {
            planes: [(0, 0, 0); 3],
            block_plane: vec![],
            block_xy: vec![],
            block_mb: vec![],
            raster: Default::default(),
            superblocks: vec![],
            mb_blocks: vec![],
            luma_blocks: bw * bh,
        };
        for (p, &(w, h)) in dims.iter().enumerate() {
            l.planes[p] = (w, h, l.block_plane.len());
            l.raster[p] = vec![0; w * h];
            for sby in 0..h.div_ceil(4) {
                for sbx in 0..w.div_ceil(4) {
                    let first = l.block_plane.len() as u32;
                    for &(dx, dy) in &HILBERT {
                        let (x, y) = (sbx * 4 + dx as usize, sby * 4 + dy as usize);
                        if x < w && y < h {
                            l.raster[p][y * w + x] = l.block_plane.len() as u32;
                            l.block_plane.push(p as u8);
                            l.block_xy.push((x as u32, y as u32));
                        }
                    }
                    l.superblocks
                        .push((first, l.block_plane.len() as u32 - first));
                }
            }
        }
        let (mw, mh) = (bw / 2, bh / 2);
        let mut mb_index = vec![0u32; mw * mh];
        for sby in 0..mh.div_ceil(2) {
            for sbx in 0..mw.div_ceil(2) {
                for (dx, dy) in [(0, 0), (0, 1), (1, 1), (1, 0)] {
                    let (mx, my) = (sbx * 2 + dx, sby * 2 + dy);
                    if mx >= mw || my >= mh {
                        continue;
                    }
                    mb_index[my * mw + mx] = l.mb_blocks.len() as u32;
                    let luma = |x: usize, y: usize| l.raster[0][y * bw + x];
                    let mut blocks = vec![
                        luma(2 * mx, 2 * my),
                        luma(2 * mx + 1, 2 * my),
                        luma(2 * mx, 2 * my + 1),
                        luma(2 * mx + 1, 2 * my + 1),
                    ];
                    let cw = dims[1].0;
                    for p in 1..3 {
                        let at = |x: usize, y: usize| l.raster[p][y * cw + x];
                        match info.pixel_format {
                            0 => blocks.push(at(mx, my)),
                            2 => blocks.extend([at(mx, 2 * my), at(mx, 2 * my + 1)]),
                            _ => blocks.extend([
                                at(2 * mx, 2 * my),
                                at(2 * mx + 1, 2 * my),
                                at(2 * mx, 2 * my + 1),
                                at(2 * mx + 1, 2 * my + 1),
                            ]),
                        }
                    }
                    l.mb_blocks.push(blocks);
                }
            }
        }
        l.block_mb = (0..l.block_plane.len())
            .map(|b| {
                let (x, y) = l.block_xy[b];
                let (x, y) = (x as usize, y as usize);
                let (mx, my) = match (l.block_plane[b], info.pixel_format) {
                    (0, _) | (_, 3) => (x / 2, y / 2),
                    (_, 2) => (x, y / 2),
                    _ => (x, y),
                };
                mb_index[my * mw + mx]
            })
            .collect();
        l
    }
}

/// Long-run bit string decode of `n` flags.
fn long_runs(r: &mut Bits, n: usize, out: &mut Vec<bool>) {
    out.clear();
    if n == 0 {
        return;
    }
    let mut bit = r.bit() == 1;
    loop {
        let (start, extra) = match r.ones(6) {
            0 => (1, 0),
            1 => (2, 1),
            2 => (4, 1),
            3 => (6, 2),
            4 => (10, 3),
            5 => (18, 4),
            _ => (34, 12),
        };
        let run = start + r.read(extra) as usize;
        let run_to = (out.len() + run).min(n);
        out.resize(run_to, bit);
        if out.len() == n {
            return;
        }
        bit = if run == 4129 { r.bit() == 1 } else { !bit };
    }
}

/// Short-run bit string decode of `n` flags.
fn short_runs(r: &mut Bits, n: usize, out: &mut Vec<bool>) {
    out.clear();
    if n == 0 {
        return;
    }
    let mut bit = r.bit() == 1;
    loop {
        let (start, extra) = match r.ones(5) {
            0 => (1, 1),
            1 => (3, 1),
            2 => (5, 1),
            3 => (7, 2),
            4 => (11, 2),
            _ => (15, 4),
        };
        let run = start + r.read(extra) as usize;
        out.resize((out.len() + run).min(n), bit);
        if out.len() == n {
            return;
        }
        bit = !bit;
    }
}

/// One motion vector component.
fn mv_component(r: &mut Bits, raw: bool) -> i32 {
    if raw {
        let m = r.read(5) as i32;
        return if r.bit() == 1 { -m } else { m };
    }
    let (mag, sign) = match r.read(3) {
        0 => return 0,
        1 => return 1,
        2 => return -1,
        3 => (2, r.bit()),
        4 => (3, r.bit()),
        5 => (4 + r.read(2) as i32, r.bit()),
        6 => (8 + r.read(3) as i32, r.bit()),
        _ => (16 + r.read(4) as i32, r.bit()),
    };
    if sign == 1 { -mag } else { mag }
}

/// Divides with rounding half away from zero by `2^shift`.
fn round_shift(v: i32, shift: u32) -> i32 {
    (v + (v >> 31) + (1 << (shift - 1))) >> shift
}

const C1: i32 = 64277;
const C2: i32 = 60547;
const C3: i32 = 54491;
const C4: i32 = 46341;
const C5: i32 = 36410;
const C6: i32 = 25080;
const C7: i32 = 12785;

fn idct8(y: [i32; 8]) -> [i32; 8] {
    let t16 = |v: i32| v as i16 as i32;
    let mut t = [0i32; 8];
    t[0] = (C4 * t16(y[0] + y[4])) >> 16;
    t[1] = (C4 * t16(y[0] - y[4])) >> 16;
    t[2] = ((C6 * y[2]) >> 16) - ((C2 * y[6]) >> 16);
    t[3] = ((C2 * y[2]) >> 16) + ((C6 * y[6]) >> 16);
    t[4] = ((C7 * y[1]) >> 16) - ((C1 * y[7]) >> 16);
    t[5] = ((C3 * y[5]) >> 16) - ((C5 * y[3]) >> 16);
    t[6] = ((C5 * y[5]) >> 16) + ((C3 * y[3]) >> 16);
    t[7] = ((C1 * y[1]) >> 16) + ((C7 * y[7]) >> 16);
    let r = t[4] + t[5];
    t[5] = (C4 * t16(t[4] - t[5])) >> 16;
    t[4] = r;
    let r = t[7] + t[6];
    t[6] = (C4 * t16(t[7] - t[6])) >> 16;
    t[7] = r;
    (t[0], t[3]) = (t[0] + t[3], t[0] - t[3]);
    (t[1], t[2]) = (t[1] + t[2], t[1] - t[2]);
    (t[6], t[5]) = (t[6] + t[5], t[6] - t[5]);
    [
        t16(t[0] + t[7]),
        t16(t[1] + t[6]),
        t16(t[2] + t[5]),
        t16(t[3] + t[4]),
        t16(t[3] - t[4]),
        t16(t[2] - t[5]),
        t16(t[1] - t[6]),
        t16(t[0] - t[7]),
    ]
}

/// The 2D inverse DCT of dequantized coefficients in natural order; rows bottom to top.
fn idct(dqc: &[i32; 64]) -> [i32; 64] {
    let mut res = [0i32; 64];
    for ri in 0..8 {
        let x = idct8(dqc[ri * 8..ri * 8 + 8].try_into().unwrap());
        res[ri * 8..ri * 8 + 8].copy_from_slice(&x);
    }
    for ci in 0..8 {
        let x = idct8(std::array::from_fn(|ri| res[ri * 8 + ci]));
        for ri in 0..8 {
            res[ri * 8 + ci] = (x[ri] + 8) >> 4;
        }
    }
    res
}

fn lflim(r: i32, l: i32) -> i32 {
    if r <= -2 * l || r >= 2 * l {
        0
    } else if r <= -l {
        -r - 2 * l
    } else if r < l {
        r
    } else {
        -r + 2 * l
    }
}

/// Filters across the edge between `p[1]` and `p[2]`, where `p[i]` is at `at + i * step`.
fn filter_edge(px: &mut [u8], at: usize, step: usize, l: i32) {
    let p: [i32; 4] = std::array::from_fn(|i| px[at + i * step] as i32);
    let f = lflim((p[0] - 3 * p[1] + 3 * p[2] - p[3] + 4) >> 3, l);
    px[at + step] = (p[1] + f).clamp(0, 255) as u8;
    px[at + 2 * step] = (p[2] - f).clamp(0, 255) as u8;
}

/// A Theora decoder: feed it the stream's data packets in order.
pub struct Decoder {
    pub info: Info,
    setup: Setup,
    layout: Layout,
    golden: Frame,
    prev: Frame,
    cur: Frame,
    started: bool,
    coded: Vec<bool>,
    coded_list: Vec<u32>,
    modes: Vec<u8>,
    mvs: Vec<(i32, i32)>,
    qii: Vec<u8>,
    coeffs: Vec<[i16; 64]>,
    ncoeffs: Vec<u8>,
    tis: Vec<u8>,
    bits: Vec<bool>,
}

impl Decoder {
    /// Checks the three header packets without allocating the frame buffers a decoder needs.
    pub fn check(ident: &[u8], comment: &[u8], setup: &[u8]) -> Result<Info> {
        Ok(Self::headers(ident, comment, setup)?.0)
    }

    fn headers(ident: &[u8], comment: &[u8], setup: &[u8]) -> Result<(Info, Setup)> {
        let info = Info::parse(ident)?;
        header(comment, 0x81)?;
        Ok((info, Setup::parse(setup)?))
    }

    /// A decoder for the stream with these three header packets.
    pub fn new(ident: &[u8], comment: &[u8], setup: &[u8]) -> Result<Decoder> {
        let (info, setup) = Self::headers(ident, comment, setup)?;
        let layout = Layout::new(&info);
        let (sx, sy) = info.chroma_shift();
        let (w, h) = (info.frame_width as usize, info.frame_height as usize);
        let plane = |w: usize, h: usize| Plane {
            width: w,
            height: h,
            pixels: vec![0; w * h],
        };
        let frame = [
            plane(w, h),
            plane(w >> sx, h >> sy),
            plane(w >> sx, h >> sy),
        ];
        let nbs = layout.block_plane.len();
        let nmbs = layout.mb_blocks.len();
        Ok(Decoder {
            info,
            setup,
            golden: frame.clone(),
            prev: frame.clone(),
            cur: frame,
            started: false,
            coded: vec![false; nbs],
            coded_list: Vec::with_capacity(nbs),
            modes: vec![0; nmbs],
            mvs: vec![(0, 0); nbs],
            qii: vec![0; nbs],
            coeffs: vec![[0; 64]; nbs],
            ncoeffs: vec![0; nbs],
            tis: vec![0; nbs],
            bits: Vec::new(),
            layout,
        })
    }

    /// True if `packet` is a key frame (intra coded).
    pub fn is_keyframe(packet: &[u8]) -> bool {
        packet.first().is_some_and(|b| b & 0xc0 == 0)
    }

    /// Decodes the next frame. An empty packet repeats the previous frame. A stream must start
    /// with a key frame; a packet that fails leaves the frame as it was.
    pub fn decode(&mut self, packet: &[u8]) -> Result<()> {
        if packet.is_empty() {
            return if self.started {
                Ok(())
            } else {
                Err(Error("no key frame yet"))
            };
        }
        let mut r = Bits::new(packet);
        if r.bit() != 0 {
            return Err(Error("not a data packet"));
        }
        let inter = r.bit() == 1;
        if inter && !self.started {
            return Err(Error("no key frame yet"));
        }
        let mut qis = vec![r.read(6) as usize];
        while qis.len() < 3 && r.bit() == 1 {
            qis.push(r.read(6) as usize);
        }
        if !inter && r.read(3) != 0 {
            return Err(Error("reserved frame header bits set"));
        }
        self.coded_flags(&mut r, inter);
        self.read_modes(&mut r, inter);
        if inter {
            self.read_mvs(&mut r);
        }
        self.read_qii(&mut r, qis.len());
        self.read_tokens(&mut r)?;
        self.undo_dc_prediction();
        self.reconstruct(&qis);
        self.loop_filter(self.setup.lflims[qis[0]] as i32);
        std::mem::swap(&mut self.prev, &mut self.cur);
        if !inter {
            self.golden.clone_from(&self.prev);
            self.started = true;
        }
        Ok(())
    }

    fn coded_flags(&mut self, r: &mut Bits, inter: bool) {
        let nbs = self.coded.len();
        self.coded_list.clear();
        if !inter {
            self.coded.fill(true);
            self.coded_list.extend(0..nbs as u32);
            return;
        }
        let sbs = &self.layout.superblocks;
        let mut partial = Vec::new();
        long_runs(r, sbs.len(), &mut partial);
        let mut full = Vec::new();
        long_runs(r, partial.iter().filter(|&&p| !p).count(), &mut full);
        let n = sbs
            .iter()
            .zip(&partial)
            .filter(|&(_, &p)| p)
            .map(|(s, _)| s.1 as usize)
            .sum();
        short_runs(r, n, &mut self.bits);
        let (mut fi, mut bi) = (0, 0);
        for (&(first, count), &p) in sbs.iter().zip(&partial) {
            let f = if p {
                false
            } else {
                fi += 1;
                full[fi - 1]
            };
            for b in first..first + count {
                let c = if p {
                    bi += 1;
                    self.bits[bi - 1]
                } else {
                    f
                };
                self.coded[b as usize] = c;
                if c {
                    self.coded_list.push(b);
                }
            }
        }
    }

    fn read_modes(&mut self, r: &mut Bits, inter: bool) {
        if !inter {
            self.modes.fill(INTRA);
            return;
        }
        let scheme = r.read(3) as usize;
        let mut alphabet = [0u8; 8];
        match scheme {
            0 => {
                for mode in 0..8 {
                    alphabet[r.read(3) as usize] = mode;
                }
            }
            1..=6 => alphabet = ALPHABETS[scheme - 1],
            _ => {}
        }
        for (m, blocks) in self.layout.mb_blocks.iter().enumerate() {
            self.modes[m] = if blocks[..4].iter().any(|&b| self.coded[b as usize]) {
                if scheme == 7 {
                    r.read(3) as u8
                } else {
                    alphabet[r.ones(7) as usize]
                }
            } else {
                0
            };
        }
    }

    fn read_mvs(&mut self, r: &mut Bits) {
        let raw = r.bit() == 1;
        let (mut last1, mut last2) = ((0, 0), (0, 0));
        let pf = self.info.pixel_format;
        for (m, blocks) in self.layout.mb_blocks.iter().enumerate() {
            let mode = self.modes[m];
            let mv = match mode {
                INTER_MV_FOUR => {
                    let mut luma = [(0, 0); 4];
                    let mut last = (0, 0);
                    for (i, &b) in blocks[..4].iter().enumerate() {
                        if self.coded[b as usize] {
                            last = (mv_component(r, raw), mv_component(r, raw));
                            luma[i] = last;
                        }
                        self.mvs[b as usize] = luma[i];
                    }
                    let sum = |idx: &[usize]| {
                        idx.iter()
                            .fold((0, 0), |a, &i| (a.0 + luma[i].0, a.1 + luma[i].1))
                    };
                    let chroma: Vec<(i32, i32)> = match pf {
                        0 => {
                            let s = sum(&[0, 1, 2, 3]);
                            vec![(round_shift(s.0, 2), round_shift(s.1, 2)); 2]
                        }
                        2 => {
                            let (lo, hi) = (sum(&[0, 1]), sum(&[2, 3]));
                            let lo = (round_shift(lo.0, 1), round_shift(lo.1, 1));
                            let hi = (round_shift(hi.0, 1), round_shift(hi.1, 1));
                            vec![lo, hi, lo, hi]
                        }
                        _ => [luma, luma].concat(),
                    };
                    for (&b, mv) in blocks[4..].iter().zip(chroma) {
                        self.mvs[b as usize] = mv;
                    }
                    (last2, last1) = (last1, last);
                    continue;
                }
                GOLDEN_MV => (mv_component(r, raw), mv_component(r, raw)),
                INTER_MV_LAST2 => {
                    let mv = last2;
                    (last2, last1) = (last1, mv);
                    mv
                }
                INTER_MV_LAST => last1,
                INTER_MV => {
                    let mv = (mv_component(r, raw), mv_component(r, raw));
                    (last2, last1) = (last1, mv);
                    mv
                }
                _ => (0, 0),
            };
            for &b in blocks {
                self.mvs[b as usize] = mv;
            }
        }
    }

    fn read_qii(&mut self, r: &mut Bits, nqis: usize) {
        for &b in &self.coded_list {
            self.qii[b as usize] = 0;
        }
        for q in 0..nqis.saturating_sub(1) as u8 {
            let n = self
                .coded_list
                .iter()
                .filter(|&&b| self.qii[b as usize] == q)
                .count();
            long_runs(r, n, &mut self.bits);
            let mut bits = self.bits.iter();
            for &b in &self.coded_list {
                if self.qii[b as usize] == q {
                    self.qii[b as usize] += *bits.next().unwrap() as u8;
                }
            }
        }
    }

    fn read_tokens(&mut self, r: &mut Bits) -> Result<()> {
        for &b in &self.coded_list {
            self.tis[b as usize] = 0;
        }
        let (mut eobs, mut htl, mut htc) = (0usize, 0, 0);
        let luma = self.layout.luma_blocks as u32;
        for ti in 0..64usize {
            if ti <= 1 {
                htl = r.read(4) as usize;
                htc = r.read(4) as usize;
            }
            let group = match ti {
                0 => 0,
                1..=5 => 1,
                6..=14 => 2,
                15..=27 => 3,
                _ => 4,
            };
            for i in 0..self.coded_list.len() {
                let b = self.coded_list[i] as usize;
                if self.tis[b] as usize != ti {
                    continue;
                }
                self.ncoeffs[b] = ti as u8;
                if eobs > 0 {
                    self.coeffs[b][ti..].fill(0);
                    self.tis[b] = 64;
                    eobs -= 1;
                    continue;
                }
                let table = 16 * group + if (b as u32) < luma { htl } else { htc };
                let token = self.setup.huff[table].decode(r);
                if token < 7 {
                    eobs = match token {
                        0..=2 => token as usize + 1,
                        3 => r.read(2) as usize + 4,
                        4 => r.read(3) as usize + 8,
                        5 => r.read(4) as usize + 16,
                        _ => r.read(12) as usize,
                    };
                    if eobs == 0 {
                        // A zero run ends every block still open.
                        let open = self
                            .coded_list
                            .iter()
                            .filter(|&&c| self.tis[c as usize] < 64);
                        eobs = open.count();
                    }
                    self.coeffs[b][ti..].fill(0);
                    self.ncoeffs[b] = ti as u8;
                    self.tis[b] = 64;
                    eobs -= 1;
                    continue;
                }
                let sign = |r: &mut Bits, v: i16| if r.bit() == 1 { -v } else { v };
                // (zeros before the value, the value; 0 with no value for a pure zero run)
                let (zeros, value) = match token {
                    7 => (r.read(3) as usize + 1, 0),
                    8 => (r.read(6) as usize + 1, 0),
                    9 => (0, 1),
                    10 => (0, -1),
                    11 => (0, 2),
                    12 => (0, -2),
                    13..=16 => (0, sign(r, token as i16 - 10)),
                    17..=22 => {
                        let s = r.bit();
                        let (base, bits) = [(7, 1), (9, 2), (13, 3), (21, 4), (37, 5), (69, 9)]
                            [token as usize - 17];
                        let m = base + r.read(bits) as i16;
                        (0, if s == 1 { -m } else { m })
                    }
                    23..=27 => (token as usize - 22, sign(r, 1)),
                    28 => {
                        let s = r.bit();
                        (r.read(2) as usize + 6, if s == 1 { -1 } else { 1 })
                    }
                    29 => {
                        let s = r.bit();
                        (r.read(3) as usize + 10, if s == 1 { -1 } else { 1 })
                    }
                    30 => {
                        let s = r.bit();
                        let m = r.read(1) as i16 + 2;
                        (1, if s == 1 { -m } else { m })
                    }
                    _ => {
                        let s = r.bit();
                        let m = r.read(1) as i16 + 2;
                        (r.read(1) as usize + 2, if s == 1 { -m } else { m })
                    }
                };
                let run = zeros + (value != 0) as usize;
                if ti + run > 64 {
                    return Err(Error("token runs past the block"));
                }
                self.coeffs[b][ti..ti + zeros].fill(0);
                if value != 0 {
                    self.coeffs[b][ti + zeros] = value;
                    self.ncoeffs[b] = (ti + run) as u8;
                }
                self.tis[b] = (ti + run) as u8;
            }
        }
        Ok(())
    }

    fn undo_dc_prediction(&mut self) {
        let l = &self.layout;
        for p in 0..3 {
            let (w, h, _) = l.planes[p];
            let mut last = [0i32; 3];
            for y in 0..h {
                for x in 0..w {
                    let b = l.raster[p][y * w + x] as usize;
                    if !self.coded[b] {
                        continue;
                    }
                    let rf = REFERENCE[self.modes[l.block_mb[b] as usize] as usize];
                    let mut used = 0;
                    let mut dc = [0i32; 4];
                    for (i, (dx, dy)) in [(-1, 0), (-1, -1), (0, -1), (1, -1)]
                        .into_iter()
                        .enumerate()
                    {
                        let (nx, ny) = (x as isize + dx, y as isize + dy);
                        if nx < 0 || ny < 0 || nx >= w as isize {
                            continue;
                        }
                        let n = l.raster[p][ny as usize * w + nx as usize] as usize;
                        if self.coded[n]
                            && REFERENCE[self.modes[l.block_mb[n] as usize] as usize] == rf
                        {
                            used |= 1 << i;
                            dc[i] = self.coeffs[n][0] as i32;
                        }
                    }
                    let pred = if used == 0 {
                        last[rf]
                    } else {
                        let (w8, div) = DC_WEIGHTS[used];
                        let mut pred = (0..4).map(|i| w8[i] * dc[i]).sum::<i32>() / div;
                        if used & 7 == 7 {
                            if (pred - dc[2]).abs() > 128 {
                                pred = dc[2];
                            } else if (pred - dc[0]).abs() > 128 {
                                pred = dc[0];
                            } else if (pred - dc[1]).abs() > 128 {
                                pred = dc[1];
                            }
                        }
                        pred
                    };
                    let v = (self.coeffs[b][0] as i32 + pred) as i16;
                    self.coeffs[b][0] = v;
                    last[rf] = v as i32;
                }
            }
        }
    }

    fn reconstruct(&mut self, qis: &[usize]) {
        let (sx, sy) = self.info.chroma_shift();
        let l = &self.layout;
        for b in 0..self.coded.len() {
            let p = l.block_plane[b] as usize;
            let (bx, by) = l.block_xy[b];
            let (x0, y0) = (bx as usize * 8, by as usize * 8);
            let mut out = [0i32; 64];
            if !self.coded[b] {
                let src = &self.prev[p];
                for y in 0..8 {
                    let at = (y0 + y) * src.width + x0;
                    for x in 0..8 {
                        out[y * 8 + x] = src.pixels[at + x] as i32;
                    }
                }
            } else {
                let mode = self.modes[l.block_mb[b] as usize];
                let qti = (mode != INTRA) as usize;
                match REFERENCE[mode as usize] {
                    0 => out.fill(128),
                    rf => {
                        let refp = if rf == 1 {
                            &self.prev[p]
                        } else {
                            &self.golden[p]
                        };
                        let (xs, ys) = if p == 0 { (1, 1) } else { (1 + sx, 1 + sy) };
                        predict(refp, x0, y0, self.mvs[b], (xs, ys), &mut out);
                    }
                }
                let q = &self.setup.qmat[qti][p];
                let c = &self.coeffs[b];
                let res = if self.ncoeffs[b] < 2 {
                    [((c[0] as i32 * q[qis[0]][0] as i32 + 15) >> 5) as i16 as i32; 64]
                } else {
                    let ac = &q[qis[self.qii[b] as usize]];
                    let mut dqc = [0i32; 64];
                    dqc[0] = (c[0] as i32 * q[qis[0]][0] as i32) as i16 as i32;
                    for zz in 1..64 {
                        let ci = ZIGZAG[zz];
                        dqc[ci] = (c[zz] as i32 * ac[ci] as i32) as i16 as i32;
                    }
                    idct(&dqc)
                };
                for (o, r) in out.iter_mut().zip(res) {
                    *o += r;
                }
            }
            let dst = &mut self.cur[p];
            for y in 0..8 {
                let at = (y0 + y) * dst.width + x0;
                for x in 0..8 {
                    dst.pixels[at + x] = out[y * 8 + x].clamp(0, 255) as u8;
                }
            }
        }
    }

    fn loop_filter(&mut self, l: i32) {
        if l == 0 {
            return;
        }
        let lay = &self.layout;
        for p in 0..3 {
            let (bw, bh, _) = lay.planes[p];
            let plane = &mut self.cur[p];
            let w = plane.width;
            let px = &mut plane.pixels;
            for by in 0..bh {
                for bx in 0..bw {
                    let coded = |x: usize, y: usize| self.coded[lay.raster[p][y * bw + x] as usize];
                    if !coded(bx, by) {
                        continue;
                    }
                    let (x0, y0) = (bx * 8, by * 8);
                    if bx > 0 {
                        for y in 0..8 {
                            filter_edge(px, (y0 + y) * w + x0 - 2, 1, l);
                        }
                    }
                    if by > 0 {
                        for x in 0..8 {
                            filter_edge(px, (y0 - 2) * w + x0 + x, w, l);
                        }
                    }
                    if bx + 1 < bw && !coded(bx + 1, by) {
                        for y in 0..8 {
                            filter_edge(px, (y0 + y) * w + x0 + 6, 1, l);
                        }
                    }
                    if by + 1 < bh && !coded(bx, by + 1) {
                        for x in 0..8 {
                            filter_edge(px, (y0 + 6) * w + x0 + x, w, l);
                        }
                    }
                }
            }
        }
    }

    /// The picture region's planes (Y', Cb, Cr), rows top to bottom; chroma planes cover the
    /// chroma samples the picture touches.
    pub fn planes(&self) -> [Vec<u8>; 3] {
        let i = &self.info;
        let (sx, sy) = i.chroma_shift();
        std::array::from_fn(|p| {
            let (xs, ys) = if p == 0 { (0, 0) } else { (sx, sy) };
            let plane = &self.prev[p];
            let (x0, x1) = (i.pic_x >> xs, (i.pic_x + i.pic_width).div_ceil(1 << xs));
            let (t0, t1) = (i.pic_y >> ys, (i.pic_y + i.pic_height).div_ceil(1 << ys));
            let mut out = Vec::new();
            for t in t0..t1 {
                let row = (plane.height - 1 - t as usize) * plane.width;
                out.extend_from_slice(&plane.pixels[row + x0 as usize..row + x1 as usize]);
            }
            out
        })
    }

    /// The picture region as RGBA8 (BT.601 video range, opaque), rows top to bottom.
    pub fn rgba(&self) -> Vec<u8> {
        let i = &self.info;
        let (sx, sy) = i.chroma_shift();
        let [y, cb, cr] = &self.prev;
        let mut out = Vec::with_capacity((i.pic_width * i.pic_height * 4) as usize);
        for t in i.pic_y..i.pic_y + i.pic_height {
            let fy = y.height - 1 - t as usize;
            let crow = (fy >> sy) * cb.width;
            for fx in i.pic_x as usize..(i.pic_x + i.pic_width) as usize {
                let l = (y.pixels[fy * y.width + fx] as i32 - 16) * 76309;
                let u = cb.pixels[crow + (fx >> sx)] as i32 - 128;
                let v = cr.pixels[crow + (fx >> sx)] as i32 - 128;
                let c = |x: i32| ((x + 32768) >> 16).clamp(0, 255) as u8;
                out.extend([
                    c(l + 104597 * v),
                    c(l - 25675 * u - 53279 * v),
                    c(l + 132201 * u),
                    255,
                ]);
            }
        }
        out
    }
}

/// The motion-compensated predictor of the block at (`x0`, `y0`): one whole-sample position,
/// or the average of the positions truncated toward and away from zero when the vector has a
/// fraction. `shift` is the vector's fraction bits per axis.
fn predict(
    refp: &Plane,
    x0: usize,
    y0: usize,
    mv: (i32, i32),
    shift: (u32, u32),
    out: &mut [i32; 64],
) {
    let split = |v: i32, s: u32| {
        let whole = v / (1 << s);
        let away = whole + if v % (1 << s) != 0 { v.signum() } else { 0 };
        (whole, away)
    };
    let (x1, x2) = split(mv.0, shift.0);
    let (y1, y2) = split(mv.1, shift.1);
    let (w, h) = (refp.width as i32, refp.height as i32);
    let at =
        |x: i32, y: i32| refp.pixels[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize] as i32;
    for by in 0..8 {
        for bx in 0..8 {
            let (x, y) = (x0 as i32 + bx, y0 as i32 + by);
            let a = at(x + x1, y + y1);
            out[(by * 8 + bx) as usize] = if (x1, y1) == (x2, y2) {
                a
            } else {
                (a + at(x + x2, y + y2)) >> 1
            };
        }
    }
}
