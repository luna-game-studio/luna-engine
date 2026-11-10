//! Painting: a node's `draw` records become primitives with Godot's `draw_*` semantics.
//! Rectangles, circles and lines are analytic primitives (anti-aliased in the shader);
//! polylines, arcs and polygons are tessellated into triangles here.

use luna_ecs::{Entity, Registry};
use luna_renderer::{PrimKind, UI_NO_TEXTURE, UiPrim, pack_color, prim_flags as pf};

use super::cmd::*;
use super::tess::{self, Tri};

type V2 = [f32; 2];
type V4 = [f32; 4];

/// Where a texture's pixels are: a published texture id and the image's rect in it (x, y,
/// width, height in texels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TexRef {
    pub id: u32,
    pub atlas: V4,
}

/// A node's primitives. `UiPrim::xform` is 0 for the node's space and `k` for `customs[k - 1]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Painted {
    pub prims: Vec<UiPrim>,
    pub customs: Vec<[f32; 6]>,
    /// Texture and style box entities the drawing reads: it is painted again when they change.
    pub textures: Vec<Entity>,
}

struct Reader<'a> {
    w: &'a [u32],
    i: usize,
}

impl Reader<'_> {
    fn u(&mut self) -> u32 {
        self.i += 1;
        self.w.get(self.i - 1).copied().unwrap_or(0)
    }
    fn f(&mut self) -> f32 {
        f32::from_bits(self.u())
    }
    fn b(&mut self) -> bool {
        self.u() != 0
    }
    fn v2(&mut self) -> V2 {
        [self.f(), self.f()]
    }
    fn v4(&mut self) -> V4 {
        [self.f(), self.f(), self.f(), self.f()]
    }
    fn tex(&mut self) -> Option<Entity> {
        let bits = u64::from(self.u()) | u64::from(self.u()) << 32;
        Entity::from_bits(bits).filter(|_| bits != 0)
    }
    fn list<const N: usize>(&mut self, n: u32) -> Vec<[f32; N]> {
        (0..n.min(self.w.len() as u32))
            .map(|_| std::array::from_fn(|_| self.f()))
            .collect()
    }
}

pub(crate) struct Painter<'a> {
    pub(crate) out: Painted,
    pub(crate) xform: u32,
    /// Reads the style boxes the drawing uses.
    pub(crate) registry: &'a Registry,
    texture: &'a mut dyn FnMut(Entity) -> Option<TexRef>,
}

/// The primitives of a `draw` blob. `texture` places a texture entity and says where it is
/// (`None`: nothing is drawn with it).
pub(crate) fn paint(
    bytes: &[u8],
    registry: &Registry,
    texture: &mut dyn FnMut(Entity) -> Option<TexRef>,
) -> Painted {
    let mut p = Painter {
        out: Painted::default(),
        xform: 0,
        registry,
        texture,
    };
    for (op, words) in records(bytes) {
        p.record(op, &mut Reader { w: &words, i: 0 });
    }
    p.out
}

/// Godot's `Rect2::abs`: a rect with a non-negative size.
fn abs_rect(r: V4) -> V4 {
    [
        r[0] + r[2].min(0.0),
        r[1] + r[3].min(0.0),
        r[2].abs(),
        r[3].abs(),
    ]
}

fn grow(r: V4, by: f32) -> V4 {
    [r[0] - by, r[1] - by, r[2] + 2.0 * by, r[3] + 2.0 * by]
}

impl Painter<'_> {
    pub(crate) fn prim(&mut self, kind: PrimKind, flags: u32) -> &mut UiPrim {
        self.out.prims.push(UiPrim {
            kind_flags: kind as u32 | flags,
            texture: UI_NO_TEXTURE,
            xform: self.xform,
            ..UiPrim::default()
        });
        self.out.prims.last_mut().unwrap()
    }

    pub(crate) fn texture(&mut self, e: Option<Entity>) -> Option<TexRef> {
        let e = e?;
        if !self.out.textures.contains(&e) {
            self.out.textures.push(e);
        }
        (self.texture)(e)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rounded_box(
        &mut self,
        rect: V4,
        radii: V4,
        borders: V4,
        fill: V4,
        border: V4,
        center: bool,
        aa: bool,
    ) {
        let flags = if center { pf::DRAW_CENTER } else { 0 } | if aa { pf::AA } else { 0 };
        let p = self.prim(PrimKind::Box, flags);
        (p.rect, p.p0, p.p1) = (rect, radii, borders);
        (p.c0, p.c1) = (pack_color(fill), pack_color(border));
    }

    fn line(&mut self, from: V2, to: V2, color: V4, width: f32, aa: bool) {
        let p = self.prim(PrimKind::Line, if aa { pf::AA } else { 0 });
        p.rect = [from[0], from[1], to[0], to[1]];
        p.p0[0] = if width < 0.0 { -1.0 } else { width };
        p.c0 = pack_color(color);
    }

    fn triangle(&mut self, t: Tri, uvs: [V2; 3], tex: Option<TexRef>) {
        let p = self.prim(PrimKind::Triangle, 0);
        p.rect = [t.p[0][0], t.p[0][1], t.p[1][0], t.p[1][1]];
        p.p0 = [t.p[2][0], t.p[2][1], uvs[2][0], uvs[2][1]];
        (p.c0, p.c1, p.c2) = (pack_color(t.c[0]), pack_color(t.c[1]), pack_color(t.c[2]));
        let halves = |uv: V2| {
            u32::from(luna_renderer::half(uv[0])) | u32::from(luna_renderer::half(uv[1])) << 16
        };
        (p.extra, p.extra2) = (halves(uvs[0]), halves(uvs[1]));
        if let Some(t) = tex {
            (p.texture, p.p1) = (t.id, t.atlas);
        }
    }

    fn triangles(&mut self, tris: Vec<Tri>) {
        for t in tris {
            self.triangle(t, [[0.0; 2]; 3], None);
        }
    }

    /// A textured rect: negative `rect` or `src` sizes flip, as Godot's region rects.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn image(
        &mut self,
        kind: PrimKind,
        t: TexRef,
        rect: V4,
        src: V4,
        color: V4,
        mut flags: u32,
    ) -> &mut UiPrim {
        for (axis, flip) in [(2, pf::FLIP_H), (3, pf::FLIP_V)] {
            if (rect[axis] < 0.0) != (src[axis] < 0.0) {
                flags |= flip;
            }
        }
        let p = self.prim(kind, flags);
        (p.rect, p.p0) = (abs_rect(rect), abs_rect(src));
        (p.texture, p.p1, p.c0) = (t.id, t.atlas, pack_color(color));
        p
    }

    fn points_colors(r: &mut Reader) -> (Vec<V4>, Vec<V2>, Vec<V2>) {
        let (nc, np, nu) = (r.u(), r.u(), r.u());
        (r.list(nc), r.list(np), r.list(nu))
    }

    fn polygon(&mut self, points: &[V2], colors: &[V4], uvs: &[V2], tex: Option<TexRef>) {
        let color = |i: usize| match colors.len() {
            0 => [1.0; 4],
            1 => colors[0],
            _ => colors.get(i).copied().unwrap_or([1.0; 4]),
        };
        let uv = |i: usize| uvs.get(i).copied().unwrap_or([0.0; 2]);
        for [a, b, c] in tess::triangulate(points) {
            let t = Tri {
                p: [points[a], points[b], points[c]],
                c: [color(a), color(b), color(c)],
            };
            self.triangle(t, [uv(a), uv(b), uv(c)], tex);
        }
    }

    fn polyline(&mut self, points: &[V2], colors: &[V4], width: f32, aa: bool) {
        if points.len() < 2 {
            return;
        }
        if width < 0.0 {
            for (i, w) in points.windows(2).enumerate() {
                let c = colors
                    .get(i)
                    .or(colors.first())
                    .copied()
                    .unwrap_or([1.0; 4]);
                self.line(w[0], w[1], c, -1.0, false);
            }
            return;
        }
        let colors = if colors.is_empty() {
            &[[1.0; 4]][..]
        } else {
            colors
        };
        self.triangles(tess::polyline(points, colors, width, aa));
    }

    fn record(&mut self, op: u16, r: &mut Reader) {
        match op {
            SET_TRANSFORM => {
                let m: [f32; 6] = std::array::from_fn(|_| r.f());
                if m == crate::IDENTITY {
                    self.xform = 0;
                } else {
                    self.out.customs.push(m);
                    self.xform = self.out.customs.len() as u32;
                }
            }
            RECT => {
                let (rect, color, filled, width, aa) =
                    (abs_rect(r.v4()), r.v4(), r.b(), r.f(), r.b());
                let none = [0.0; 4];
                if filled || width >= rect[2] || width >= rect[3] {
                    let rect = if filled {
                        rect
                    } else {
                        grow(rect, 0.5 * width)
                    };
                    self.rounded_box(rect, none, none, color, none, true, aa);
                } else if width < 0.0 {
                    self.rounded_box(rect, none, [-1.0; 4], none, color, false, false);
                } else {
                    let rect = grow(rect, 0.5 * width);
                    self.rounded_box(rect, none, [width; 4], none, color, false, aa);
                }
            }
            LINE => {
                let (from, to, color, width, aa) = (r.v2(), r.v2(), r.v4(), r.f(), r.b());
                self.line(from, to, color, width, aa);
            }
            DASHED_LINE => {
                let (from, to, color, width) = (r.v2(), r.v2(), r.v4(), r.f());
                let (dash, aligned, aa) = (r.f(), r.b(), r.b());
                if dash <= 0.0 {
                    return;
                }
                match tess::dashes(from, to, dash, aligned) {
                    None => self.line(from, to, color, width, aa),
                    Some(points) => {
                        for pair in points.as_chunks::<2>().0 {
                            self.line(pair[0], pair[1], color, width, aa);
                        }
                    }
                }
            }
            POLYLINE => {
                let (width, aa) = (r.f(), r.b());
                let (colors, points, _) = Self::points_colors(r);
                self.polyline(&points, &colors, width, aa);
            }
            MULTILINE => {
                let (width, aa) = (r.f(), r.b());
                let (colors, points, _) = Self::points_colors(r);
                for (i, pair) in points.as_chunks::<2>().0.iter().enumerate() {
                    let c = colors
                        .get(i)
                        .or(colors.first())
                        .copied()
                        .unwrap_or([1.0; 4]);
                    self.line(pair[0], pair[1], c, width, aa);
                }
            }
            POLYGON => {
                let tex = r.tex();
                let (colors, points, uvs) = Self::points_colors(r);
                let tex = self.texture(tex);
                self.polygon(&points, &colors, &uvs, tex);
            }
            PRIMITIVE => {
                let tex = r.tex();
                let (colors, points, uvs) = Self::points_colors(r);
                let tex = self.texture(tex);
                let c = |i: usize| {
                    colors
                        .get(i)
                        .or(colors.first())
                        .copied()
                        .unwrap_or([1.0; 4])
                };
                let uv = |i: usize| uvs.get(i).copied().unwrap_or([0.0; 2]);
                match points.len() {
                    1 => {
                        let [x, y] = points[0];
                        self.line([x - 0.5, y], [x + 0.5, y], c(0), -1.0, false);
                    }
                    2 => self.line(points[0], points[1], c(0), -1.0, false),
                    3 | 4 => {
                        for [a, b, d] in [[0, 1, 2], [0, 2, 3]].into_iter().take(points.len() - 2) {
                            let t = Tri {
                                p: [points[a], points[b], points[d]],
                                c: [c(a), c(b), c(d)],
                            };
                            self.triangle(t, [uv(a), uv(b), uv(d)], tex);
                        }
                    }
                    _ => {}
                }
            }
            CIRCLE => {
                let (center, radius, color) = (r.v2(), r.f(), r.v4());
                let (filled, width, aa) = (r.b(), r.f(), r.b());
                let circle = |radius: f32| {
                    [
                        center[0] - radius,
                        center[1] - radius,
                        2.0 * radius,
                        2.0 * radius,
                    ]
                };
                let none = [0.0; 4];
                if filled || width >= 2.0 * radius {
                    let radius = if filled { radius } else { radius + 0.5 * width };
                    self.rounded_box(circle(radius), [radius; 4], none, color, none, true, aa);
                } else if width < 0.0 {
                    self.rounded_box(
                        circle(radius),
                        [radius; 4],
                        [-1.0; 4],
                        none,
                        color,
                        false,
                        false,
                    );
                } else {
                    let outer = radius + 0.5 * width;
                    self.rounded_box(
                        circle(outer),
                        [outer; 4],
                        [width; 4],
                        none,
                        color,
                        false,
                        aa,
                    );
                }
            }
            ARC => {
                let (center, radius, start, end, count) = (r.v2(), r.f(), r.f(), r.f(), r.u());
                let (color, width, aa) = (r.v4(), r.f(), r.b());
                if count >= 2 {
                    let points = tess::arc(center, radius, start, end, count);
                    self.polyline(&points, &[color], width, aa);
                }
            }
            TEXTURE => {
                let (tex, pos, modulate) = (r.tex(), r.v2(), r.v4());
                if let Some(t) = self.texture(tex) {
                    let size = [t.atlas[2], t.atlas[3]];
                    let full = [0.0, 0.0, size[0], size[1]];
                    self.image(
                        PrimKind::Image,
                        t,
                        [pos[0], pos[1], size[0], size[1]],
                        full,
                        modulate,
                        0,
                    );
                }
            }
            TEXTURE_RECT => {
                let (tex, rect, tile, modulate, transpose) =
                    (r.tex(), r.v4(), r.b(), r.v4(), r.b());
                if let Some(t) = self.texture(tex) {
                    let src = if tile {
                        [0.0, 0.0, rect[2].abs(), rect[3].abs()]
                    } else {
                        [0.0, 0.0, t.atlas[2], t.atlas[3]]
                    };
                    let flags =
                        if tile { pf::TILE } else { 0 } | if transpose { pf::TRANSPOSE } else { 0 };
                    self.image(PrimKind::Image, t, rect, src, modulate, flags);
                }
            }
            TEXTURE_RECT_REGION => {
                let (tex, rect, src, modulate) = (r.tex(), r.v4(), r.v4(), r.v4());
                let (transpose, clip_uv) = (r.b(), r.b());
                if let Some(t) = self.texture(tex) {
                    let flags = if transpose { pf::TRANSPOSE } else { 0 }
                        | if clip_uv { pf::CLIP_UV } else { 0 };
                    self.image(PrimKind::Image, t, rect, src, modulate, flags);
                }
            }
            MSDF_RECT_REGION => {
                let (tex, rect, src, modulate) = (r.tex(), r.v4(), r.v4(), r.v4());
                let (outline, range, scale) = (r.f(), r.f(), r.f());
                if let Some(t) = self.texture(tex) {
                    let p = self.image(PrimKind::GlyphMsdf, t, rect, src, modulate, 0);
                    p.extra = range.to_bits();
                    p.extra2 = (outline / scale / 4.0).to_bits();
                }
            }
            LCD_RECT_REGION => {
                let (tex, rect, src, modulate) = (r.tex(), r.v4(), r.v4(), r.v4());
                if let Some(t) = self.texture(tex) {
                    self.image(PrimKind::GlyphLcd, t, rect, src, modulate, 0);
                }
            }
            BOX => {
                let (rect, radii, borders, fill, border) = (r.v4(), r.v4(), r.v4(), r.v4(), r.v4());
                let (center, aa) = (r.b(), r.b());
                self.rounded_box(rect, radii, borders, fill, border, center, aa);
            }
            SHADOW => {
                let (rect, radii, color, size) = (r.v4(), r.v4(), r.v4(), r.f());
                let p = self.prim(PrimKind::Shadow, 0);
                (p.rect, p.p0, p.c0, p.extra) =
                    (rect, radii, pack_color(color), size.max(0.0).to_bits());
            }
            NINE_PATCH => {
                let (tex, rect, src, margins, modulate) = (r.tex(), r.v4(), r.v4(), r.v4(), r.v4());
                let (h, v, center) = (r.u().min(2), r.u().min(2), r.b());
                if let Some(t) = self.texture(tex) {
                    let flags = h << pf::NINE_H_SHIFT
                        | v << pf::NINE_V_SHIFT
                        | if center { pf::DRAW_CENTER } else { 0 };
                    let p = self.image(PrimKind::NinePatch, t, rect, src, modulate, flags);
                    p.c1 = pack_color(margins);
                }
            }
            GRADIENT => {
                let kind = match r.u() {
                    1 => PrimKind::GradientRadial,
                    2 => PrimKind::GradientConic,
                    _ => PrimKind::GradientLinear,
                };
                let (rect, params, from, to) = (r.v4(), r.v4(), r.v4(), r.v4());
                let p = self.prim(kind, 0);
                (p.rect, p.p0, p.c0, p.c1) = (rect, params, pack_color(from), pack_color(to));
            }
            GLYPH => {
                let (tex, rect, src, color) = (r.tex(), r.v4(), r.v4(), r.v4());
                if let Some(t) = self.texture(tex) {
                    self.image(PrimKind::GlyphGray, t, rect, src, color, 0);
                }
            }
            STYLE_BOX => {
                let (e, rect) = (r.tex(), r.v4());
                self.style_box(e, rect);
            }
            _ => log::warn!("unknown draw op {op} skipped"),
        }
    }
}
