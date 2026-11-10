//! Drawing a rich text label (Godot's `NOTIFICATION_DRAW` and `_draw_line` passes). Behind the
//! text: the `normal` and `focus` boxes, the loading bar, table cells, `[bgcolor]` boxes, the
//! selection and images. The glyphs: drop caps, then shadow outlines, shadows, outlines and
//! fills, each glyph moved and coloured by its effects. In front of the text: underlines, hint
//! dashes, strikethroughs and `[fgcolor]` boxes.
//!
//! One paint computes all three; the node keeps them until the glyph and front hooks of the
//! same paint take them.

use std::collections::HashMap;

use luna_ecs::{Entity, Registry, component};
use luna_text::GlyphFlags;
use luna_text::rich::{ItemKind, MetaUnderline, RichDoc, RichDraw, RichGlyph, View};

use super::*;
use crate::draw::DrawList;
use crate::style::{DATA_STYLEBOX, StyleBox, resolve};
use crate::text::LabelStyle;
use crate::widgets::color::from_ok_hsv;
use crate::widgets::label::GlyphDraw;

/// Blob of a rich text label: one [`RichFxGlyph`] per glyph under a custom effect, written by
/// `luna.ui` after layout; modules change them before `luna.ui.draw` draws.
pub const RICH_FX_BLOB: &str = "luna-ui::fx";
/// Blob of a rich text label: each custom effect item's options, one line per item:
/// `<item>` then `<key>=<value>` pairs, tab separated.
pub const RICH_FX_ENV_BLOB: &str = "luna-ui::fx_env";

component! {
    /// A custom rich text effect (Godot's `RichTextEffect`): `[name …]` tags of every rich
    /// text label become its effect items (`name` is a symbol). The glyphs under them get
    /// [`RichFxGlyph`] records in the label's `luna-ui::fx` blob after each layout, which the
    /// effect's module changes before drawing.
    #[derive(Default)]
    pub struct UiTextEffect { pub name: u32 }
}

/// One glyph of a custom effect (Godot's `CharFXTransform`), in blob [`RICH_FX_BLOB`]. `luna.ui`
/// fills it in after layout; the effect's module may change `offset` (added to the glyph's),
/// `color` (replaces its colour from its tags and fade), `visible` and `glyph_index` before
/// `luna.ui.draw`. `glyph` is the glyph's place in the label's draw order, `range` its document
/// characters, `relative_index` its first character less the effect item's, `elapsed` the
/// label's effect time.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct RichFxGlyph {
    pub effect: u64,
    pub item: u32,
    pub glyph: u32,
    pub range: [u32; 2],
    pub relative_index: u32,
    pub glyph_index: u32,
    pub glyph_flags: u32,
    pub glyph_count: u32,
    pub elapsed: f32,
    pub visible: u32,
    pub offset: [f32; 2],
    pub color: [f32; 4],
}

/// What one paint of a label made.
pub(super) struct Painted {
    glyphs: Vec<GlyphDraw>,
    front: Vec<u8>,
    style: LabelStyle,
}

/// The theme values drawing reads.
struct Look {
    base: [f32; 4],
    outline_size: f32,
    outline_color: [f32; 4],
    shadow: [f32; 4],
    shadow_offset: [f32; 2],
    shadow_outline: f32,
    selection: [f32; 4],
    selected_font: [f32; 4],
    underline_alpha: f32,
    strike_alpha: f32,
    pad: [f32; 2],
}

impl Look {
    fn new(registry: &Registry, e: Entity) -> Self {
        let c = |n| color(registry, e, n);
        let i = |n| int(registry, e, n) as f32;
        Look {
            base: c("default_color"),
            outline_size: i("outline_size"),
            outline_color: c("font_outline_color"),
            shadow: c("font_shadow_color"),
            shadow_offset: [i("shadow_offset_x"), i("shadow_offset_y")],
            shadow_outline: i("shadow_outline_size"),
            selection: c("selection_color"),
            selected_font: c("font_selected_color"),
            underline_alpha: i("underline_alpha") / 100.0,
            strike_alpha: i("strikethrough_alpha") / 100.0,
            pad: [i("text_highlight_h_padding"), i("text_highlight_v_padding")],
        }
    }
}

/// What node `e` shows: its layout drawn in its current view.
pub(super) fn drawn(
    registry: &Registry,
    e: Entity,
    node: &mut Node,
    r: &UiRichText,
) -> (RichDraw, View) {
    let st = state(registry, e);
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    lay_out(registry, e, r, node, st.wrap);
    let (inset, offset, bottom) = inset(registry, e);
    let bar_w =
        find_bar(registry, e).map_or(0.0, |b| layout::arrangers::kid(registry, b).bound_min()[0]);
    let view = View {
        size,
        offset,
        inset,
        margin_bottom: bottom,
        scroll: st.scroll,
        v_align: r.v_align,
        layout_rtl: is_rtl(registry, e),
        scroll_w: if st.bar { bar_w } else { 0.0 },
    };
    (node.layout.draws(&node.doc, &view), view)
}

/// Behind the text of node `e`; computes the glyphs and the front for the same paint.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    let Some(&r) = registry.get::<UiRichText>(e).filter(|_| draws(registry, e)) else {
        return vec![];
    };
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let rect = [0.0, 0.0, size[0], size[1]];
    let mut behind = DrawList::new();
    if let Some(b) = value(registry, e, DATA_STYLEBOX, "normal").entity() {
        behind.style_box(b, rect);
    }
    let focused = (registry.get::<UiState>(e)).is_some_and(|s| s.flags & STATE_FOCUS_VISIBLE != 0);
    if focused && let Some(b) = value(registry, e, DATA_STYLEBOX, "focus").entity() {
        behind.style_box(b, rect);
    }
    let (Some(t), Some(docs)) = (
        crate::text::read(registry),
        crate::widgets::rich_text::RICH_DOCS.get(registry),
    ) else {
        return behind.to_bytes();
    };
    let mut nodes = docs.nodes.lock().unwrap();
    let Some(node) = nodes.get_mut(&e) else {
        return behind.to_bytes();
    };
    let (d, view) = drawn(registry, e, node, &r);
    loading_bar(registry, e, &r, node, &view, &mut behind);
    let look = Look::new(registry, e);
    let st = state(registry, e);
    let doc = &node.doc;
    cells(registry, e, doc, &d, &mut behind);
    let mut front = DrawList::new();
    boxes(doc, &d, &look, &mut behind, &mut front);
    selection(&d, st.selection, look.selection, &mut behind);
    images(doc, &d, &mut behind);
    let db = t.db();
    decorations(doc, &d, &look, &r, st.hovered, db, &mut front);
    let fx = fx_records(registry, e);
    let glyphs = glyphs(doc, &d, &look, st, &fx);
    let font = value(registry, e, crate::style::DATA_FONT, "normal_font").entity();
    node.painted = Some(Painted {
        glyphs,
        front: front.to_bytes(),
        style: text::raster_style(registry, &t, font),
    });
    behind.to_bytes()
}

/// The glyphs of node `e` (painted with [`drawing`] just before).
pub(crate) fn text_draws(
    registry: &Registry,
    e: Entity,
    _size: [f32; 2],
) -> Option<(LabelStyle, Vec<GlyphDraw>)> {
    let docs = crate::widgets::rich_text::RICH_DOCS.get(registry)?;
    let mut nodes = docs.nodes.lock().unwrap();
    let p = nodes.get_mut(&e)?.painted.as_mut()?;
    Some((p.style.clone(), std::mem::take(&mut p.glyphs)))
}

/// In front of node `e`'s text: underlines, hint dashes, strikethroughs and `[fgcolor]` boxes.
pub(crate) fn front(registry: &Registry, e: Entity) -> Vec<u8> {
    let Some(docs) = crate::widgets::rich_text::RICH_DOCS
        .get(registry)
        .filter(|_| draws(registry, e))
    else {
        return vec![];
    };
    let mut nodes = docs.nodes.lock().unwrap();
    (nodes.get_mut(&e).and_then(|n| n.painted.take())).map_or(vec![], |p| p.front)
}

/// Godot's threaded loading bar: after `progress_bar_delay` milliseconds of layout in the
/// background, a progress bar along the bottom (the ProgressBar `background` and `fill`).
fn loading_bar(
    registry: &Registry,
    e: Entity,
    r: &UiRichText,
    node: &Node,
    v: &View,
    out: &mut DrawList,
) {
    if !r.threaded || node.done || r.progress_bar_delay <= 0 {
        return;
    }
    if (now(registry) - node.loading_since) * 1000.0 < r.progress_bar_delay as f64 {
        return;
    }
    let sb_w =
        find_bar(registry, e).map_or(0.0, |b| layout::arrangers::kid(registry, b).bound_min()[0]);
    let x = v.offset[0];
    let y = v.size[1] - v.offset[1] - sb_w;
    let w = v.size[0] - (v.offset[0] + sb_w) * 2.0;
    let bg = resolve(registry, e, DATA_STYLEBOX, "background", "ProgressBar").entity();
    let fill = resolve(registry, e, DATA_STYLEBOX, "fill", "ProgressBar").entity();
    if let Some(b) = bg {
        out.style_box(b, [x, y, w, sb_w]);
    }
    if let Some(f) = fill {
        let min = StyleBox::get(registry, f).map_or(0.0, |b| b.min_size()[0]);
        let fw = (loaded(node) * (w - min)).round() + min;
        let fx = if is_rtl(registry, e) { x + w - fw } else { x };
        out.style_box(f, [fx, y, fw, sb_w]);
    }
}

/// Table cells: the row's background (a cell's own, else the theme's for odd and even rows,
/// the first row odd) and the border.
fn cells(registry: &Registry, e: Entity, doc: &RichDoc, d: &RichDraw, out: &mut DrawList) {
    let odd = color(registry, e, "table_odd_row_bg");
    let even = color(registry, e, "table_even_row_bg");
    let border = color(registry, e, "table_border");
    let or = |c: [f32; 4], theme: [f32; 4]| if c == [0.0; 4] { theme } else { c };
    for c in &d.cells {
        let ItemKind::Frame(f) = &doc.items()[c.item as usize].kind else {
            continue;
        };
        let bg = if c.row % 2 == 0 {
            or(f.odd_row_bg, odd)
        } else {
            or(f.even_row_bg, even)
        };
        if bg[3] > 0.0 {
            out.rect(c.rect, bg, true, -1.0, false);
        }
        let b = or(f.border, border);
        if b[3] > 0.0 {
            out.rect(c.rect, b, false, -1.0, false);
        }
    }
}

/// Runs of glyphs of one line sharing a value `key` picks (none ends a run): the value and the
/// run's x from and to.
fn runs<T: PartialEq + Copy>(
    d: &RichDraw,
    line: u32,
    mut key: impl FnMut(&RichGlyph) -> Option<T>,
) -> Vec<(T, f32, f32)> {
    let mut out: Vec<(T, f32, f32)> = vec![];
    let mut open = false;
    for g in d.glyphs.iter().filter(|g| g.line == line) {
        let pen = g.at[0] - g.glyph.offset[0];
        match key(g) {
            Some(k) if open && out.last().is_some_and(|r| r.0 == k) => {
                out.last_mut().unwrap().2 = pen + g.glyph.advance;
            }
            Some(k) => {
                out.push((k, pen, pen + g.glyph.advance));
                open = true;
            }
            None => open = false,
        }
    }
    out
}

/// `[bgcolor]` boxes behind and `[fgcolor]` boxes in front: each run of a colour, widened by
/// the highlight padding.
fn boxes(doc: &RichDoc, d: &RichDraw, look: &Look, behind: &mut DrawList, front: &mut DrawList) {
    for (li, l) in d.lines.iter().enumerate() {
        let li = li as u32;
        let [hp, vp] = look.pad;
        let rect = |x0: f32, x1: f32| {
            [
                x0 - hp,
                l.rect[1] - vp,
                x1 - x0 + 2.0 * hp,
                l.rect[3] + 2.0 * vp,
            ]
        };
        let bg = runs(d, li, |g| {
            doc.find(g.item, |k| match k {
                ItemKind::BgColor(c) => Some(*c),
                _ => None,
            })
        });
        for (c, x0, x1) in bg {
            behind.rect(rect(x0, x1), c, true, -1.0, false);
        }
        let fg = runs(d, li, |g| {
            doc.find(g.item, |k| match k {
                ItemKind::FgColor(c) => Some(*c),
                _ => None,
            })
        });
        for (c, x0, x1) in fg {
            front.rect(rect(x0, x1), c, true, -1.0, false);
        }
    }
}

/// Whether document character `c` is selected (`selection` is Godot's from and to, both
/// included; -1 for none).
fn is_selected(selection: [i32; 2], c: u32) -> bool {
    selection[0] >= 0 && (selection[0]..=selection[1]).contains(&(c as i32))
}

/// The selection: each line's run of selected glyphs, the line's height.
fn selection(d: &RichDraw, selection: [i32; 2], color: [f32; 4], out: &mut DrawList) {
    if selection[0] < 0 {
        return;
    }
    for (li, l) in d.lines.iter().enumerate() {
        for (_, x0, x1) in runs(d, li as u32, |g| {
            is_selected(selection, g.char).then_some(())
        }) {
            out.rect(
                [x0, l.rect[1], x1 - x0, l.rect[3]],
                color,
                true,
                -1.0,
                false,
            );
        }
    }
}

/// Images in their rects tinted by their colour; padded ones at most their texture's size,
/// centred.
fn images(doc: &RichDoc, d: &RichDraw, out: &mut DrawList) {
    for o in &d.objects {
        let ItemKind::Image(img) = &doc.items()[o.item as usize].kind else {
            continue;
        };
        let Some(tex) = Entity::from_bits(img.image) else {
            continue;
        };
        let mut rect = o.rect;
        if img.pad {
            let w = rect[2].min(img.texture_size[0]);
            let h = rect[3].min(img.texture_size[1]);
            rect = [
                rect[0] + (rect[2] - w) / 2.0,
                rect[1] + (rect[3] - h) / 2.0,
                w,
                h,
            ];
        }
        let r = img.region;
        if r[2] > 0.0 && r[3] > 0.0 {
            out.texture_rect_region(tex, rect, r, img.color, false, false);
        } else {
            out.texture_rect(tex, rect, false, img.color, false);
        }
    }
}

/// The glyph's colour from its tags (a drop cap's own, a list prefix's row's).
fn tag_color(doc: &RichDoc, g: &RichGlyph, base: [f32; 4]) -> [f32; 4] {
    match &doc.items()[g.item as usize].kind {
        ItemKind::Dropcap(dc) => dc.color,
        _ => doc.find_color(g.item, base),
    }
}

/// Underlines (`[u]`, and links with `meta_underlined` as their mode says), dashed hint
/// underlines (with `hint_underlined`) and strikethroughs, each a run of one colour.
fn decorations(
    doc: &RichDoc,
    d: &RichDraw,
    look: &Look,
    r: &UiRichText,
    hovered: i32,
    db: &luna_text::FontDb,
    out: &mut DrawList,
) {
    let faded = |c: [f32; 4], a: f32| [c[0], c[1], c[2], c[3] * a];
    for (li, l) in d.lines.iter().enumerate() {
        let li = li as u32;
        let first = d
            .glyphs
            .iter()
            .find(|g| g.line == li && g.glyph.font.is_some());
        let Some(m) = first.map(|g| db.metrics(g.glyph.font.unwrap(), g.glyph.size)) else {
            continue;
        };
        let width = m.underline_thickness.max(1.0);
        let y = l.baseline + m.underline_position;
        let under = runs(d, li, |g| {
            let color = tag_color(doc, g, look.base);
            let own = doc.find(g.item, |k| match k {
                ItemKind::Underline(c) => Some(*c),
                _ => None,
            });
            let meta = || {
                let i = doc.find_item(g.item, |k| matches!(k, ItemKind::Meta { .. }))?;
                let ItemKind::Meta { underline, .. } = &doc.items()[i as usize].kind else {
                    return None;
                };
                let on = match underline {
                    MetaUnderline::Always => true,
                    MetaUnderline::Never => false,
                    MetaUnderline::OnHover => hovered == i as i32,
                };
                on.then_some([0.0; 4])
            };
            let c = own.or_else(|| meta().filter(|_| r.meta_underlined))?;
            Some(match c[3] {
                0.0 => faded(color, look.underline_alpha),
                _ => c,
            })
        });
        for (c, x0, x1) in under {
            out.line([x0, y], [x1, y], c, width, false);
        }
        let hints = runs(d, li, |g| {
            let hint = doc.find_item(g.item, |k| matches!(k, ItemKind::Hint(_)));
            hint.filter(|_| r.hint_underlined)
                .map(|_| faded(tag_color(doc, g, look.base), look.underline_alpha))
        });
        for (c, x0, x1) in hints {
            let dash = (2.0 * width).max(2.0);
            out.dashed_line([x0, y], [x1, y], c, width, dash, true, false);
        }
        let sy = l.rect[1] + l.rect[3] / 2.0;
        let strikes = runs(d, li, |g| {
            let c = doc.find(g.item, |k| match k {
                ItemKind::Strikethrough(c) => Some(*c),
                _ => None,
            })?;
            Some(match c[3] {
                0.0 => faded(tag_color(doc, g, look.base), look.strike_alpha),
                _ => c,
            })
        });
        for (c, x0, x1) in strikes {
            out.line([x0, sy], [x1, sy], c, width, false);
        }
    }
}

/// The custom effect records of node `e`.
fn fx_records(registry: &Registry, e: Entity) -> Vec<RichFxGlyph> {
    let bytes = (registry.blob_id(RICH_FX_BLOB))
        .and_then(|id| registry.blob(e, id))
        .unwrap_or(&[]);
    let n = bytes.len() / size_of::<RichFxGlyph>();
    bytemuck::pod_collect_to_vec(&bytes[..n * size_of::<RichFxGlyph>()])
}

/// Godot's `Math::ease`.
fn ease(x: f32, c: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if c > 0.0 {
        if c < 1.0 {
            1.0 - (1.0 - x).powf(1.0 / c)
        } else {
            x.powf(c)
        }
    } else if c < 0.0 {
        if x < 0.5 {
            (x * 2.0).powf(-c) * 0.5
        } else {
            (1.0 - (1.0 - (x - 0.5) * 2.0).powf(-c)) * 0.5 + 0.5
        }
    } else {
        0.0
    }
}

/// Godot's `Math::pingpong`.
fn pingpong(v: f32, len: f32) -> f32 {
    if len == 0.0 {
        return 0.0;
    }
    let f = (v - len) / (len * 2.0);
    ((f - f.floor()) * len * 2.0 - len).abs()
}

/// A random 64-bit value for shake item `item` in period `n` (splitmix64), standing for
/// Godot's per-item random numbers so a frame draws the same at any frame rate.
fn shake_rng(item: u32, n: i64) -> u64 {
    let mut z = (u64::from(item) << 32 ^ n as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Where glyph `g` moves and how its colour changes: fade, the custom records, then the
/// built-in effects innermost first. A glyph of the cluster before it (`cluster`), or joined
/// to it (`joined`) under an effect that keeps joined glyphs together, reuses the offset of
/// the glyph before it (`prev`, per effect item).
#[allow(clippy::too_many_arguments)]
fn effects(
    doc: &RichDoc,
    g: &RichGlyph,
    cluster: bool,
    joined: bool,
    t: f32,
    custom: &[&RichFxGlyph],
    prev: &mut HashMap<u32, [f32; 2]>,
    color: &mut [f32; 4],
    visible: &mut bool,
) -> ([f32; 2], u32) {
    let items = doc.items();
    let mut off = [0.0f32; 2];
    let mut id = g.glyph.id;
    if let Some(f) = doc.find_item(g.item, |k| matches!(k, ItemKind::Fade { .. }))
        && let ItemKind::Fade { start, length } = items[f as usize].kind
    {
        let from = items[f as usize].char_ofs as i64 + start as i64;
        let mut a = 1.0;
        if g.char as i64 >= from {
            a = (1.0 - (g.char as i64 - from) as f32 / length as f32).max(0.0);
        }
        color[3] = a;
    }
    for r in custom {
        off = [off[0] + r.offset[0], off[1] + r.offset[1]];
        *color = r.color;
        *visible &= r.visible != 0;
        id = r.glyph_index;
    }
    let x = g.at[0] / 50.0;
    for c in doc.chain(g.item) {
        let mut moved =
            |prev: &mut HashMap<u32, [f32; 2]>, joins: bool, o: &dyn Fn() -> [f32; 2]| {
                let p = prev.entry(c).or_default();
                if !(cluster || joined && joins) {
                    *p = o();
                }
                off = [off[0] + p[0], off[1] + p[1]];
            };
        match items[c as usize].kind {
            ItemKind::Shake {
                strength,
                rate,
                connected: joins,
            } => moved(prev, joins, &|| {
                let period = 1.0 / rate.max(f32::EPSILON);
                let n = (t / period).floor();
                let within = t - n * period;
                let rot = g.char % 64;
                let angle = |v: u64| {
                    let v = v.rotate_right(rot) % 2_147_483_647;
                    v as f32 / 2_147_483_647.0 * std::f32::consts::TAU
                };
                let cur = angle(shake_rng(c, n as i64));
                let old = angle(shake_rng(c, n as i64 - 1));
                let k = (within / (0.5 / rate)).min(1.0);
                let lerp = |a: f32, b: f32| a + (b - a) * k;
                let s = strength as f32 / 10.0;
                [
                    lerp(old.sin(), cur.sin()) * s,
                    lerp(old.cos(), cur.cos()) * s,
                ]
            }),
            ItemKind::Wave {
                frequency,
                amplitude,
                connected: joins,
            } => moved(prev, joins, &|| {
                [0.0, (frequency * t + x).sin() * amplitude / 10.0]
            }),
            ItemKind::Tornado {
                radius,
                frequency,
                connected: joins,
            } => moved(prev, joins, &|| {
                let a = frequency * t + x;
                [a.sin() * radius, a.cos() * radius]
            }),
            ItemKind::Rainbow {
                saturation,
                value,
                frequency,
                speed,
            } => {
                let h = frequency.max(0.0) * (t * speed + x).abs();
                *color = from_ok_hsv(h, saturation, value, color[3]);
            }
            ItemKind::Pulse {
                color: pulse,
                frequency,
                ease: e,
            } => {
                let k = ease(pingpong(t, 1.0 / frequency) * frequency, e);
                for i in 0..4 {
                    color[i] += (color[i] * pulse[i] - color[i]) * k;
                }
            }
            _ => {}
        }
    }
    (off, id)
}

/// Every glyph's passes, back to front: drop caps (outline, fill), then shadow outlines,
/// shadows, outlines and fills (selected glyphs in `font_selected_color` when it is set).
fn glyphs(
    doc: &RichDoc,
    d: &RichDraw,
    look: &Look,
    st: UiRichTextState,
    fx: &[RichFxGlyph],
) -> Vec<GlyphDraw> {
    let mut passes: [Vec<GlyphDraw>; 5] = Default::default();
    let mut prev = HashMap::new();
    let t = if st.loaded >= 1.0 { st.fx_time } else { 0.0 };
    let draw = |g: &RichGlyph, at: [f32; 2], id: u32, color: [f32; 4], outline: f32| GlyphDraw {
        font: g.glyph.font,
        id,
        size: g.glyph.size,
        flags: g.glyph.flags,
        at,
        color,
        outline,
    };
    let mut fx = fx.iter().peekable();
    for (i, g) in d.glyphs.iter().enumerate() {
        let mut custom = vec![];
        while let Some(r) = fx.next_if(|r| r.glyph <= i as u32) {
            if r.glyph == i as u32 && r.range[0] == g.char {
                custom.push(r);
            }
        }
        if let ItemKind::Dropcap(dc) = &doc.items()[g.item as usize].kind {
            if dc.outline_size > 0 && dc.outline_color[3] != 0.0 {
                passes[0].push(draw(
                    g,
                    g.at,
                    g.glyph.id,
                    dc.outline_color,
                    dc.outline_size as f32,
                ));
            }
            passes[0].push(draw(g, g.at, g.glyph.id, dc.color, 0.0));
            continue;
        }
        let mut color = tag_color(doc, g, look.base);
        let mut visible = color[3] != 0.0;
        let rtl = g.glyph.flags.contains(GlyphFlags::RTL);
        let before = i.checked_sub(1).map(|p| &d.glyphs[p]);
        let joined = if rtl {
            before.is_some_and(|b| b.glyph.flags.contains(GlyphFlags::CONNECTED))
        } else {
            g.glyph.flags.contains(GlyphFlags::CONNECTED)
        };
        let cluster = g.glyph.count == 0;
        let (off, id) = effects(
            doc,
            g,
            cluster,
            joined,
            t,
            &custom,
            &mut prev,
            &mut color,
            &mut visible,
        );
        if !visible {
            continue;
        }
        let at = [g.at[0] + off[0], g.at[1] + off[1]];
        let alpha = |c: [f32; 4]| [c[0], c[1], c[2], c[3] * color[3]];
        let shadow = alpha(look.shadow);
        let so = look.shadow_offset;
        let shifted = [at[0] + so[0], at[1] + so[1]];
        if look.shadow[3] != 0.0 && look.shadow_outline > 0.0 && g.glyph.font.is_some() {
            passes[1].push(draw(g, shifted, id, shadow, look.shadow_outline));
        }
        if look.shadow[3] != 0.0 && g.glyph.font.is_some() {
            passes[2].push(draw(g, shifted, id, shadow, 0.0));
        }
        let size = doc
            .find(g.item, |k| match k {
                ItemKind::OutlineSize(s) => Some(*s as f32),
                _ => None,
            })
            .unwrap_or(look.outline_size);
        let outline = doc
            .find(g.item, |k| match k {
                ItemKind::OutlineColor(c) => Some(*c),
                _ => None,
            })
            .unwrap_or(look.outline_color);
        if size > 0.0 && outline[3] != 0.0 && g.glyph.font.is_some() {
            passes[3].push(draw(g, at, id, alpha(outline), size));
        }
        if is_selected(st.selection, g.char) && g.line != u32::MAX && look.selected_font[3] > 0.0 {
            color = look.selected_font;
        }
        passes[4].push(draw(g, at, id, color, 0.0));
    }
    passes.into_iter().flatten().collect()
}

/// Writes the custom effect records of node `e` for this frame (after layout).
pub(super) fn write_fx(
    registry: &mut Registry,
    e: Entity,
    node: &mut Node,
    r: &UiRichText,
    effects: &[(u32, Entity)],
) {
    let fx = registry.register_blob(RICH_FX_BLOB);
    let env_id = registry.register_blob(RICH_FX_ENV_BLOB);
    let doc_has = node
        .doc
        .items()
        .iter()
        .any(|i| matches!(i.kind, ItemKind::CustomFx { .. }));
    if !doc_has {
        if registry.blob(e, fx).is_some_and(|b| !b.is_empty()) {
            registry.set_blob(e, fx, vec![]);
            registry.set_blob(e, env_id, vec![]);
        }
        return;
    }
    let st = state(registry, e);
    let (d, _) = drawn(registry, e, node, r);
    let doc = &node.doc;
    let base = color(registry, e, "default_color");
    let mut records = vec![];
    let effect_of = |name: &str| {
        let sym = registry.symbol(name)?.0;
        effects.iter().find(|(n, _)| *n == sym).map(|(_, e)| *e)
    };
    for (i, g) in d.glyphs.iter().enumerate() {
        if g.line == u32::MAX {
            continue;
        }
        for c in doc.chain(g.item) {
            let ItemKind::CustomFx { name, .. } = &doc.items()[c as usize].kind else {
                continue;
            };
            let Some(effect) = effect_of(name) else {
                continue;
            };
            let mut color = tag_color(doc, g, base);
            if let Some(f) = doc.find_item(g.item, |k| matches!(k, ItemKind::Fade { .. }))
                && let ItemKind::Fade { start, length } = doc.items()[f as usize].kind
            {
                let from = doc.items()[f as usize].char_ofs as i64 + start as i64;
                if g.char as i64 >= from {
                    color[3] = (1.0 - (g.char as i64 - from) as f32 / length as f32).max(0.0);
                } else {
                    color[3] = 1.0;
                }
            }
            let cluster = g.glyph.cluster.len() as u32;
            records.push(RichFxGlyph {
                effect: effect.to_bits(),
                item: c,
                glyph: i as u32,
                range: [g.char, g.char + cluster],
                relative_index: g.char - doc.items()[c as usize].char_ofs,
                glyph_index: g.glyph.id,
                glyph_flags: u32::from(g.glyph.flags.0),
                glyph_count: u32::from(g.glyph.count),
                elapsed: st.fx_time,
                visible: (color[3] != 0.0) as u32,
                offset: [0.0; 2],
                color,
            });
        }
    }
    let mut env = String::new();
    for (i, it) in doc.items().iter().enumerate() {
        if let ItemKind::CustomFx { env: kv, .. } = &it.kind {
            env.push_str(&i.to_string());
            for (k, v) in kv {
                env.push_str(&format!("\t{k}={v}"));
            }
            env.push('\n');
        }
    }
    registry.set_blob(e, fx, bytemuck::cast_slice(&records).to_vec());
    registry.set_blob(e, env_id, env.into_bytes());
}
