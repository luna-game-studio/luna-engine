//! Text primitives: a label's laid-out glyphs rasterized into a `GlyphAtlas` whose pages are
//! published as textures (only their dirty rectangles are uploaded), and hex boxes for
//! characters no font has.

use std::collections::HashMap;

use luna_ecs::{Entity, Registry};
use luna_renderer::{PrimKind, UI_NO_TEXTURE, UiPrim, pack_color};

use super::{Images, UiImage};
use luna_text::{
    AtlasGlyph, AtlasKind, FontDb, GlyphAtlas, GlyphFlags, GlyphKey, ImageFormat, LcdLayout,
    RasterMode, physical_size, subpixel_position,
};

use crate::draw::DrawList;
use crate::text::{self, AA_LCD, AA_NONE, UiLabel};
use crate::widgets::label;
use crate::*;

/// Edge of a glyph atlas page.
const PAGE: u32 = 1024;
/// Pages per atlas kind before the least recently used one is cleared.
const MAX_PAGES: usize = 8;

pub(crate) struct Glyphs {
    atlas: GlyphAtlas,
    /// Atlas page → texture id.
    pages: HashMap<(AtlasKind, usize), u32>,
    /// The size and direction each label was painted at.
    painted: luna_ecs::EntityMap<([f32; 2], bool)>,
}

impl Glyphs {
    pub fn new() -> Self {
        Glyphs {
            atlas: GlyphAtlas::new(PAGE, MAX_PAGES),
            pages: HashMap::new(),
            painted: Default::default(),
        }
    }

    pub fn was_painted(&self, e: Entity) -> bool {
        self.painted.contains_key(&e)
    }

    /// Whether label `e`'s size or direction differs from when it was painted.
    pub fn reshaped(&self, registry: &Registry, e: Entity) -> bool {
        self.painted.get(&e) != Some(&geometry(registry, e))
    }

    /// Glyphs used before now may be evicted to make room.
    pub fn next_frame(&mut self) {
        self.atlas.next_frame();
    }

    /// The primitives of label `e`'s `text` in its node space, and the drawing of its bitmap
    /// font glyphs; `id` hands out texture ids for new pages.
    pub fn paint(
        &mut self,
        registry: &Registry,
        e: Entity,
        text: Option<&Text>,
        id: &mut dyn FnMut() -> u32,
        ui: &mut Images,
    ) -> (Vec<UiPrim>, DrawList) {
        let (Some(text), true) = (text, crate::text::read(registry).is_some()) else {
            self.painted.remove(&e);
            return (vec![], DrawList::new());
        };
        self.painted.insert(e, text.geometry);
        match &text.drawn {
            Some(d) => self.prims(registry, d, id, ui),
            None => (vec![], DrawList::new()),
        }
    }

    /// Notes that label `e` now shows at `geometry` (size and direction).
    pub fn moved(&mut self, e: Entity, geometry: ([f32; 2], bool)) {
        self.painted.insert(e, geometry);
    }

    /// How many atlas pages were cleared so far.
    pub fn cleared(&self) -> u64 {
        self.atlas.cleared()
    }

    /// Notes that label `e` was drawn showing `text` with glyphs from `pages`, as
    /// [`Glyphs::paint`] notes it.
    pub fn painted(&mut self, registry: &Registry, e: Entity, text: Option<&Text>, pages: &[Page]) {
        match text.filter(|_| crate::text::read(registry).is_some()) {
            Some(t) => self.painted.insert(e, t.geometry),
            None => self.painted.remove(&e),
        };
        for &(kind, page) in pages {
            self.atlas.touch(kind, page);
        }
    }

    /// What [`Glyphs::paint`] would give for `text` when all its glyphs are in the atlas and on
    /// published pages already, with the pages it reads; otherwise the glyphs that are not.
    pub fn ready(
        &self,
        registry: &Registry,
        text: Option<&Text>,
    ) -> Result<(Vec<UiPrim>, DrawList, Vec<Page>), Vec<GlyphKey>> {
        let mut pages: Vec<Page> = vec![];
        let drawn = text.filter(|_| crate::text::read(registry).is_some());
        let Some(d) = drawn.and_then(|t| t.drawn.as_ref()) else {
            return Ok((vec![], DrawList::new(), pages));
        };
        let mut missing = vec![];
        let mut find = |db: &FontDb, key: GlyphKey| -> Result<Option<(AtlasGlyph, u32)>, ()> {
            let a = self.atlas.cached(db, key);
            let tex = a.flatten().and_then(|a| self.pages.get(&(a.kind, a.page)));
            match (a, tex) {
                (Some(None), _) => Ok(None),
                (Some(Some(a)), Some(&tex)) => {
                    if !pages.contains(&(a.kind, a.page)) {
                        pages.push((a.kind, a.page));
                    }
                    Ok(Some((a, tex)))
                }
                _ => {
                    // Looked for on, so every missing glyph is found at once.
                    missing.push(key);
                    Ok(None)
                }
            }
        };
        let built = build(registry, d, &mut find);
        match built {
            Some((prims, bitmaps)) if missing.is_empty() => Ok((prims, bitmaps, pages)),
            _ => Err(missing),
        }
    }

    /// Puts glyphs `keys` in the atlas and their pages on published textures.
    pub fn place(
        &mut self,
        registry: &Registry,
        keys: &[GlyphKey],
        id: &mut dyn FnMut() -> u32,
        ui: &mut Images,
    ) {
        let Some(t) = crate::text::read(registry) else {
            return;
        };
        let db = t.db();
        // Rasterized on several threads first; only placing them in the atlas is serial.
        let atlas = &self.atlas;
        let mut todo: Vec<GlyphKey> = (keys.iter())
            .filter(|&&k| atlas.cached(db, k).is_none())
            .map(|&k| atlas.stored_key(db, k))
            .collect();
        let mut seen = std::collections::HashSet::new();
        todo.retain(|&k| seen.insert(k));
        let images =
            crate::layout::par_map_from(registry, 2, &todo, |k| luna_text::rasterize(db, &k));
        let mut images: HashMap<GlyphKey, Option<luna_text::GlyphImage>> =
            todo.into_iter().zip(images).collect();
        for &key in keys {
            let image = images.remove(&self.atlas.stored_key(db, key)).flatten();
            if let Some(a) = self.atlas.glyph_rasterized(db, key, image) {
                self.pages
                    .entry((a.kind, a.page))
                    .or_insert_with(|| new_page(id(), ui));
            }
        }
    }

    /// The primitives of glyphs `d` and the drawing of its bitmap font glyphs.
    pub fn prims(
        &mut self,
        registry: &Registry,
        d: &Drawn,
        id: &mut dyn FnMut() -> u32,
        ui: &mut Images,
    ) -> (Vec<UiPrim>, DrawList) {
        let (atlas, pages) = (&mut self.atlas, &mut self.pages);
        let mut find = |db: &FontDb, key: GlyphKey| -> Result<Option<(AtlasGlyph, u32)>, ()> {
            let Some(a) = atlas.glyph(db, key) else {
                return Ok(None);
            };
            let tex = *pages
                .entry((a.kind, a.page))
                .or_insert_with(|| new_page(id(), ui));
            Ok(Some((a, tex)))
        };
        build(registry, d, &mut find).unwrap_or_default()
    }
}

/// An atlas page: its kind and number.
pub(crate) type Page = (AtlasKind, usize);

/// Where glyph `key` is drawn from: its atlas place and its page's texture; `Ok(None)` when it
/// has no image, `Err` when it cannot be found.
type Find<'a> = dyn FnMut(&FontDb, GlyphKey) -> Result<Option<(AtlasGlyph, u32)>, ()> + 'a;

/// The primitives of glyphs `d` and the drawing of its bitmap font glyphs, the glyphs found by
/// `find`; `None` when one is not found.
fn build(registry: &Registry, d: &Drawn, find: &mut Find) -> Option<(Vec<UiPrim>, DrawList)> {
    {
        let mut bitmaps = DrawList::new();
        let Some(t) = crate::text::read(registry) else {
            return Some((vec![], bitmaps));
        };
        let (style, draws, os) = (&d.style, &d.draws, d.os);
        let db = t.db();
        let mode = match (style.msdf, style.antialiasing) {
            (true, _) => RasterMode::Msdf,
            (_, AA_NONE) => RasterMode::Mono,
            (_, AA_LCD) => RasterMode::Lcd(LcdLayout::Rgb),
            _ => RasterMode::Gray,
        };
        let mut out = Vec::new();
        for g in draws {
            let Some(font) = g.font else {
                let skip = GlyphFlags::VIRTUAL | GlyphFlags::EMBEDDED_OBJECT;
                if g.outline == 0.0 && g.flags.0 & skip.0 == 0 {
                    hex_box(&mut out, g.size, g.at, g.id, g.color);
                }
                continue;
            };
            if let Some(b) = db.bitmap(font) {
                // shortcut: bitmap glyphs draw fills and shadows only, after the label's other
                // glyphs; read outline channels when bitmap fonts with outlines appear.
                let page = (b.glyphs.get(&g.id))
                    .filter(|bg| g.outline == 0.0 && bg.uv[2] > 0.0 && bg.uv[3] > 0.0);
                if let Some(bg) = page
                    && let Some(tex) = text::font_page(registry, font, bg.page)
                {
                    let s = g.size / b.size as f32;
                    let [x, y] = [g.at[0] + bg.offset[0] * s, g.at[1] + bg.offset[1] * s];
                    let rect = [x, y, bg.uv[2] * s, bg.uv[3] * s];
                    bitmaps.texture_rect_region(tex, rect, bg.uv, g.color, false, false);
                }
                continue;
            }
            let size = physical_size(g.size, os);
            let positioning = db.settings(font).subpixel_positioning;
            let (px, subpixel) = match mode {
                RasterMode::Msdf => (g.at[0] * os, 0),
                _ => subpixel_position(positioning, size, g.at[0] * os),
            };
            let key = GlyphKey {
                font,
                glyph: g.id,
                size,
                subpixel,
                mode,
                outline: (g.outline * os).round() as u16,
                sideways: g.flags.contains(GlyphFlags::SIDEWAYS),
            };
            let Some((a, tex)) = find(db, key).ok()? else {
                continue;
            };
            let py = (g.at[1] * os).round();
            let (kind, color) = match a.format {
                ImageFormat::Coverage => (PrimKind::GlyphGray, g.color),
                ImageFormat::Lcd => (PrimKind::GlyphLcd, g.color),
                ImageFormat::Msdf => (PrimKind::GlyphMsdf, g.color),
                // Colour glyphs keep their colours; the text colour gives only alpha.
                ImageFormat::Color => (PrimKind::Image, [1.0, 1.0, 1.0, g.color[3]]),
            };
            let uv = a.uv.map(f32::from);
            let mut p = UiPrim {
                rect: [
                    (px + a.rect[0]) / os,
                    (py + a.rect[1]) / os,
                    a.rect[2] / os,
                    a.rect[3] / os,
                ],
                p0: uv,
                p1: [0.0, 0.0, PAGE as f32, PAGE as f32],
                c0: pack_color(color),
                kind_flags: kind as u32,
                texture: tex,
                ..UiPrim::default()
            };
            if kind == PrimKind::GlyphMsdf {
                let s = db.settings(font);
                p.extra = (s.msdf_pixel_range as f32).to_bits();
                // The outline in distance-field texels, as Godot's MSDF outline.
                let scale = g.size / s.msdf_size.max(1) as f32;
                p.extra2 = (g.outline / scale / 4.0).to_bits();
            }
            out.push(p);
        }
        Some((out, bitmaps))
    }
}

impl Glyphs {
    /// Copies the atlas regions that changed into the published pages; true when a page was
    /// cleared to make room, so glyphs drawn from it before must be drawn again.
    pub fn upload(&mut self, ui: &mut Images) -> bool {
        let mut evicted = false;
        for d in self.atlas.take_dirty() {
            let Some(&id) = self.pages.get(&(d.kind, d.page)) else {
                continue;
            };
            let page = &self.atlas.pages(d.kind)[d.page];
            let [x, y, w, h] = d.rect;
            evicted |= w == PAGE && h == PAGE;
            let dst = &mut ui.textures.get_mut(&id).unwrap().rgba;
            let bpp = page.bytes_per_pixel();
            for row in y..y + h {
                for col in x..x + w {
                    let at = (row * PAGE + col) as usize;
                    let src = &page.data[at * bpp..at * bpp + bpp];
                    let rgba = match (d.kind, src) {
                        // shortcut: coverage pages are published as RGBA (4× the bytes); add
                        // R8 UI textures if glyph memory matters.
                        (AtlasKind::Coverage, &[a]) => [255, 255, 255, a],
                        // Colour texels are premultiplied; UI images are straight alpha.
                        (AtlasKind::Color, &[r, g, b, a]) if a > 0 && a < 255 => {
                            let s = |c: u8| {
                                ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255)
                                    as u8
                            };
                            [s(r), s(g), s(b), a]
                        }
                        (_, s) => [s[0], s[1], s[2], s[3]],
                    };
                    dst[at * 4..at * 4 + 4].copy_from_slice(&rgba);
                }
            }
            ui.written.push((id, d.rect));
        }
        evicted
    }
}

/// A text node's glyphs as laid out, before they are placed in the atlas.
pub(crate) struct Text {
    /// The size and direction they were laid out at.
    pub geometry: ([f32; 2], bool),
    /// None when nothing shows.
    pub drawn: Option<Drawn>,
    /// How the glyphs are laid out at another size without shaping or theme lookups, when
    /// only where its lines go follows the size.
    pub recipe: Option<Recipe>,
}

/// Glyphs to place in the atlas: their text style, the glyphs back to front, and the
/// oversampling.
pub(crate) struct Drawn {
    pub style: text::LabelStyle,
    pub draws: Vec<label::GlyphDraw>,
    pub os: f32,
}

/// How a label's or text button's glyphs are laid out again at another size.
pub(crate) enum Recipe {
    Label(label::Kept),
    Button(crate::widgets::button::TextBox, label::Kept),
}

impl Recipe {
    /// The glyphs at `size`; none when the lines shown would change.
    pub fn draws(&self, size: [f32; 2]) -> Option<Vec<label::GlyphDraw>> {
        match self {
            Recipe::Label(k) => k.draws(size),
            Recipe::Button(b, k) => {
                let (at, area) = b.place(size);
                let mut glyphs = k.draws(area)?;
                crate::widgets::button::shift(&mut glyphs, at);
                Some(glyphs)
            }
        }
    }
}

/// Node `e`'s glyphs when it shows text.
pub(crate) fn text(registry: &Registry, e: Entity) -> Option<Text> {
    let text =
        registry.get::<UiLabel>(e).is_some() || crate::widgets::rich_text::draws(registry, e);
    if !text || crate::text::read(registry).is_none() {
        return None;
    }
    let geometry = geometry(registry, e);
    let size = geometry.0;
    let mut recipe = None;
    let drawn = if crate::widgets::button::is_text_button(registry, e) {
        crate::widgets::button::text_draws(registry, e, size).map(|(style, draws, kept)| {
            recipe = kept.map(|(b, k)| Recipe::Button(b, k));
            (style, draws)
        })
    } else if crate::widgets::text_edit::draw::is_text(registry, e) {
        crate::widgets::text_edit::draw::text_draws(registry, e, size)
    } else if crate::widgets::code_edit_assist::is_popup(registry, e) {
        crate::widgets::code_edit_assist::text_draws(registry, e, size)
    } else if crate::widgets::rich_text::draws(registry, e) {
        crate::widgets::rich_text::text_draws(registry, e, size)
    } else if crate::widgets::item_list::is_item(registry, e) {
        crate::widgets::item_list::text_draws(registry, e, size)
    } else {
        label::draws(registry, e, size).map(|(style, draws, kept)| {
            recipe = kept.map(Recipe::Label);
            (style, draws)
        })
    };
    let drawn = drawn.map(|(style, draws)| {
        let os = if style.oversampling > 0.0 {
            style.oversampling
        } else {
            root_scale(registry, e)
        };
        Drawn { style, draws, os }
    });
    Some(Text {
        geometry,
        drawn,
        recipe,
    })
}

pub(crate) fn geometry(registry: &Registry, e: Entity) -> ([f32; 2], bool) {
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let rtl = registry.get::<UiGlobal>(e);
    (size, rtl.is_some_and(|g| g.flags & GLOBAL_RTL != 0))
}

fn new_page(id: u32, ui: &mut Images) -> u32 {
    ui.textures.insert(
        id,
        UiImage {
            width: PAGE,
            height: PAGE,
            rgba: vec![0; (PAGE * PAGE * 4) as usize],
        },
    );
    ui.written.push((id, [0, 0, PAGE, PAGE]));
    id
}

/// The scale of the root `e` is drawn in.
fn root_scale(registry: &Registry, mut e: Entity) -> f32 {
    while let Some(p) = tree::parent(registry, e) {
        e = p;
    }
    registry
        .get::<UiRoot>(e)
        .map_or(1.0, |r| if r.scale > 0.0 { r.scale } else { 1.0 })
}

/// Godot's box for a character no font has: a frame around its code in hexadecimal, two rows of
/// seven-segment digits, from the pen at `at` on the baseline.
fn hex_box(out: &mut Vec<UiPrim>, size: f32, at: [f32; 2], code: u32, color: [f32; 4]) {
    if code == 0 {
        return;
    }
    let w = if code <= 0xff {
        1
    } else if code <= 0xffff {
        2
    } else {
        3
    };
    let sz = (size / 15.0).round().max(1.0);
    let (bw, bh) = ((4 + 3 * w + (w - 1)) as f32 * sz, 15.0 * sz);
    let pos = [at[0], at[1] - (bh * 0.85).trunc()];
    let mut rect = |x: f32, y: f32, rw: f32, rh: f32| {
        out.push(UiPrim {
            rect: [pos[0] + x, pos[1] + y, rw, rh],
            c0: pack_color(color),
            kind_flags: PrimKind::Box as u32 | luna_renderer::prim_flags::DRAW_CENTER,
            texture: UI_NO_TEXTURE,
            ..UiPrim::default()
        });
    };
    rect(0.0, 0.0, sz, bh);
    rect(bw - sz, 0.0, sz, bh);
    rect(0.0, 0.0, bw, sz);
    rect(0.0, bh - sz, bw, sz);
    // Seven segments per digit, Godot's table: top, upper right, lower right, bottom, lower
    // left, upper left, middle.
    const DIGITS: [u8; 16] = [
        0x7E, 0x30, 0x6D, 0x79, 0x33, 0x5B, 0x5F, 0x70, 0x7F, 0x7B, 0x77, 0x1F, 0x4E, 0x3D, 0x4F,
        0x47,
    ];
    let nibble = |i: u32| ((code >> (4 * i)) & 0xf) as usize;
    let digits: Vec<(usize, f32, f32)> = match w {
        1 => vec![(nibble(1), 2.0, 2.0), (nibble(0), 2.0, 8.0)],
        2 => vec![
            (nibble(3), 2.0, 2.0),
            (nibble(2), 6.0, 2.0),
            (nibble(1), 2.0, 8.0),
            (nibble(0), 6.0, 8.0),
        ],
        _ => vec![
            (nibble(5), 2.0, 2.0),
            (nibble(4), 6.0, 2.0),
            (nibble(3), 10.0, 2.0),
            (nibble(2), 2.0, 8.0),
            (nibble(1), 6.0, 8.0),
            (nibble(0), 10.0, 8.0),
        ],
    };
    for (d, dx, dy) in digits {
        let bits = DIGITS[d];
        let (x, y) = (dx * sz, dy * sz);
        let segments = [
            (6, 0.0, 0.0, 3.0, 1.0),
            (5, 2.0, 0.0, 1.0, 3.0),
            (4, 2.0, 2.0, 1.0, 3.0),
            (3, 0.0, 4.0, 3.0, 1.0),
            (2, 0.0, 2.0, 1.0, 3.0),
            (1, 0.0, 0.0, 1.0, 3.0),
            (0, 0.0, 2.0, 3.0, 1.0),
        ];
        for (bit, sx, sy, sw, sh) in segments {
            if bits & (1 << bit) != 0 {
                rect(x + sx * sz, y + sy * sz, sw * sz, sh * sz);
            }
        }
    }
}
