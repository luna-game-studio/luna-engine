//! CPU glyph atlases: square pages per pixel format, packed with etagere, with dirty
//! rectangles for upload and whole-page least-recently-used eviction.

use std::collections::HashMap;

use etagere::{AllocId, AtlasAllocator, size2};

use crate::fonts::FontDb;
use crate::raster::{GlyphImage, GlyphKey, ImageFormat, RasterMode, rasterize};

/// The page set a glyph lives in.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum AtlasKind {
    /// One byte per pixel (`R8`).
    Coverage,
    /// RGBA8: colour glyphs (premultiplied) and LCD coverage.
    Color,
    /// RGBA8 distance fields.
    Msdf,
}

impl AtlasKind {
    fn index(self) -> usize {
        self as usize
    }
}

/// Where a glyph is stored and where to draw it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AtlasGlyph {
    pub kind: AtlasKind,
    pub page: usize,
    pub format: ImageFormat,
    /// x, y, width, height in page pixels, including a one-pixel transparent border.
    pub uv: [u16; 4],
    /// x, y, width, height from the pen in physical pixels (y down), covering `uv`.
    pub rect: [f32; 4],
}

/// A changed region of a page, to upload.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub kind: AtlasKind,
    pub page: usize,
    /// x, y, width, height in page pixels.
    pub rect: [u32; 4],
}

/// One square atlas texture.
pub struct AtlasPage {
    pub size: u32,
    /// Rows top to bottom, `size × bytes_per_pixel` bytes each.
    pub data: Vec<u8>,
    bpp: usize,
    allocator: AtlasAllocator,
    dirty: Option<[u32; 4]>,
    last_used: u64,
    keys: Vec<GlyphKey>,
}

impl AtlasPage {
    fn new(size: u32, bpp: usize) -> Self {
        Self {
            size,
            data: vec![0; size as usize * size as usize * bpp],
            bpp,
            allocator: AtlasAllocator::new(size2(size as i32, size as i32)),
            dirty: None,
            last_used: 0,
            keys: Vec::new(),
        }
    }

    pub fn bytes_per_pixel(&self) -> usize {
        self.bpp
    }

    fn mark_dirty(&mut self, [x, y, w, h]: [u32; 4]) {
        self.dirty = Some(match self.dirty {
            None => [x, y, w, h],
            Some([dx, dy, dw, dh]) => {
                let (x0, y0) = (x.min(dx), y.min(dy));
                [x0, y0, (x + w).max(dx + dw) - x0, (y + h).max(dy + dh) - y0]
            }
        });
    }

    fn clear(&mut self) {
        self.allocator.clear();
        self.data.fill(0);
        self.keys.clear();
        self.mark_dirty([0, 0, self.size, self.size]);
    }
}

struct Entry {
    revision: u64,
    slot: Option<(AtlasGlyph, AllocId)>,
}

/// Rasterized glyphs packed into pages. A glyph used since the last [`GlyphAtlas::next_frame`]
/// is live: its page is never evicted. When a glyph fits nowhere, the atlas adds a page while
/// it has fewer than `max_pages` of that kind, else it clears the page used longest ago that
/// holds no live glyph, else it adds a page anyway.
pub struct GlyphAtlas {
    page_size: u32,
    max_pages: usize,
    frame: u64,
    entries: HashMap<GlyphKey, Entry>,
    pages: [Vec<AtlasPage>; 3],
    cleared: u64,
}

/// The key a glyph is stored under: an MSDF image serves every size, so one is kept at the
/// font's MSDF size.
fn stored_key(db: &FontDb, key: GlyphKey) -> GlyphKey {
    match key.mode {
        RasterMode::Msdf => GlyphKey {
            size: db.settings(key.font).msdf_size * 64,
            subpixel: 0,
            outline: 0,
            ..key
        },
        _ => key,
    }
}

/// `glyph`, stored under `stored`, at the size of `key`.
fn scaled(mut glyph: AtlasGlyph, key: GlyphKey, stored: GlyphKey) -> AtlasGlyph {
    if stored.size != key.size {
        glyph.rect = glyph.rect.map(|v| v * key.size as f32 / stored.size as f32);
    }
    glyph
}

impl GlyphAtlas {
    pub fn new(page_size: u32, max_pages: usize) -> Self {
        Self {
            page_size,
            max_pages,
            frame: 1,
            entries: HashMap::new(),
            pages: [Vec::new(), Vec::new(), Vec::new()],
            cleared: 0,
        }
    }

    /// Starts a new frame: glyphs used before now may be evicted.
    pub fn next_frame(&mut self) {
        self.frame += 1;
    }

    pub fn pages(&self, kind: AtlasKind) -> &[AtlasPage] {
        &self.pages[kind.index()]
    }

    /// Changed page regions since the last call.
    pub fn take_dirty(&mut self) -> Vec<DirtyRect> {
        let mut out = Vec::new();
        for kind in [AtlasKind::Coverage, AtlasKind::Color, AtlasKind::Msdf] {
            for (page, p) in self.pages[kind.index()].iter_mut().enumerate() {
                if let Some(rect) = p.dirty.take() {
                    out.push(DirtyRect { kind, page, rect });
                }
            }
        }
        out
    }

    /// The glyph's place, rasterizing and packing it on first use or after its font's settings
    /// changed. `None` when it has nothing to draw or is larger than a page.
    /// The glyph of `key` when the atlas holds it already (`Some(None)`: it has no image), without
    /// marking its page used; `None` when it must be rasterized first.
    pub fn cached(&self, db: &FontDb, key: GlyphKey) -> Option<Option<AtlasGlyph>> {
        let stored = stored_key(db, key);
        let entry = self.entries.get(&stored)?;
        if entry.revision != db.revision(key.font) {
            return None;
        }
        Some(entry.slot.map(|(g, _)| scaled(g, key, stored)))
    }

    /// How many pages were cleared to make room so far: glyphs looked up before a clear may
    /// be gone.
    pub fn cleared(&self) -> u64 {
        self.cleared
    }

    /// Marks `page` of `kind` used this frame, as [`GlyphAtlas::glyph`] does.
    pub fn touch(&mut self, kind: AtlasKind, page: usize) {
        if let Some(p) = self.pages[kind.index()].get_mut(page) {
            p.last_used = self.frame;
        }
    }

    pub fn glyph(&mut self, db: &FontDb, key: GlyphKey) -> Option<AtlasGlyph> {
        let stored = stored_key(db, key);
        self.glyph_with(db, key, || rasterize(db, &stored))
    }

    /// The key glyph `key` is rasterized and kept under (MSDF glyphs share one image for every
    /// size), to rasterize it ahead with [`rasterize`].
    pub fn stored_key(&self, db: &FontDb, key: GlyphKey) -> GlyphKey {
        stored_key(db, key)
    }

    /// [`GlyphAtlas::glyph`] for a glyph rasterized ahead, perhaps on another thread: `image`
    /// is what [`rasterize`] gives for its [`GlyphAtlas::stored_key`], used only when the glyph
    /// is not cached.
    pub fn glyph_rasterized(
        &mut self,
        db: &FontDb,
        key: GlyphKey,
        image: Option<GlyphImage>,
    ) -> Option<AtlasGlyph> {
        self.glyph_with(db, key, || image)
    }

    fn glyph_with(
        &mut self,
        db: &FontDb,
        key: GlyphKey,
        image: impl FnOnce() -> Option<GlyphImage>,
    ) -> Option<AtlasGlyph> {
        let stored = stored_key(db, key);
        let revision = db.revision(key.font);
        let cached = self.entries.get(&stored).filter(|e| e.revision == revision);
        let slot = match cached {
            Some(entry) => entry.slot,
            None => {
                let slot = self.insert(stored, image());
                if let Some(old) = self.entries.insert(stored, Entry { revision, slot })
                    && let Some((g, id)) = old.slot
                {
                    self.pages[g.kind.index()][g.page].allocator.deallocate(id);
                }
                slot
            }
        };
        let (glyph, _) = slot?;
        self.pages[glyph.kind.index()][glyph.page].last_used = self.frame;
        Some(scaled(glyph, key, stored))
    }

    fn insert(
        &mut self,
        key: GlyphKey,
        image: Option<GlyphImage>,
    ) -> Option<(AtlasGlyph, AllocId)> {
        let image = image?;
        let (kind, bpp) = match image.format {
            ImageFormat::Coverage => (AtlasKind::Coverage, 1),
            ImageFormat::Lcd | ImageFormat::Color => (AtlasKind::Color, 4),
            ImageFormat::Msdf => (AtlasKind::Msdf, 4),
        };
        let (w, h) = (image.width + 2, image.height + 2);
        if w > self.page_size || h > self.page_size {
            return None;
        }
        let (page, alloc) = self.allocate(kind, bpp, w, h)?;
        let p = &mut self.pages[kind.index()][page];
        let (x, y) = (
            alloc.rectangle.min.x as usize,
            alloc.rectangle.min.y as usize,
        );
        // The allocation may reuse a freed glyph's pixels: clear it, border included.
        for r in y..y + h as usize {
            let start = (r * p.size as usize + x) * bpp;
            p.data[start..start + w as usize * bpp].fill(0);
        }
        let row = image.width as usize * bpp;
        for (r, src) in image.data.chunks_exact(row).enumerate() {
            let start = ((y + 1 + r) * p.size as usize + x + 1) * bpp;
            p.data[start..start + row].copy_from_slice(src);
        }
        p.mark_dirty([x as u32, y as u32, w, h]);
        p.keys.push(key);
        let s = image.scale;
        let glyph = AtlasGlyph {
            kind,
            page,
            format: image.format,
            uv: [x as u16, y as u16, w as u16, h as u16],
            rect: [image.left - s, image.top - s, w as f32 * s, h as f32 * s],
        };
        Some((glyph, alloc.id))
    }

    fn allocate(
        &mut self,
        kind: AtlasKind,
        bpp: usize,
        w: u32,
        h: u32,
    ) -> Option<(usize, etagere::Allocation)> {
        let size = size2(w as i32, h as i32);
        let pages = &mut self.pages[kind.index()];
        for (i, p) in pages.iter_mut().enumerate() {
            if let Some(a) = p.allocator.allocate(size) {
                return Some((i, a));
            }
        }
        let frame = self.frame;
        let victim = (pages.len() >= self.max_pages)
            .then(|| {
                (pages.iter().enumerate())
                    .filter(|(_, p)| p.last_used < frame)
                    .min_by_key(|(_, p)| p.last_used)
                    .map(|(i, _)| i)
            })
            .flatten();
        let page = match victim {
            Some(i) => {
                for key in std::mem::take(&mut pages[i].keys) {
                    let here =
                        |e: &Entry| e.slot.is_some_and(|(g, _)| g.kind == kind && g.page == i);
                    if self.entries.get(&key).is_some_and(here) {
                        self.entries.remove(&key);
                    }
                }
                let pages = &mut self.pages[kind.index()];
                pages[i].clear();
                self.cleared += 1;
                i
            }
            None => {
                pages.push(AtlasPage::new(self.page_size, bpp));
                pages.len() - 1
            }
        };
        let a = self.pages[kind.index()][page].allocator.allocate(size)?;
        Some((page, a))
    }
}
