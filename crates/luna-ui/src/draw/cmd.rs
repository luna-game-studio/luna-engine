//! The `draw` blob: a node's custom drawing as a sequence of records. Each record is a header
//! word (`op` in the low 16 bits, the number of data words in the high 16) and its data words
//! (`f32` or `u32`, little-endian). Colours are RGBA in the UI colour space (sRGB-encoded,
//! straight alpha); a texture is the two words of its entity's bits (0 = none).

use luna_ecs::Entity;

/// The blob name of a node's custom drawing.
pub const DRAW_BLOB: &str = "luna-ui::draw";

pub(crate) const SET_TRANSFORM: u16 = 1;
pub(crate) const RECT: u16 = 2;
pub(crate) const LINE: u16 = 3;
pub(crate) const DASHED_LINE: u16 = 4;
pub(crate) const POLYLINE: u16 = 5;
pub(crate) const MULTILINE: u16 = 6;
pub(crate) const POLYGON: u16 = 7;
pub(crate) const CIRCLE: u16 = 8;
pub(crate) const ARC: u16 = 9;
pub(crate) const TEXTURE: u16 = 10;
pub(crate) const TEXTURE_RECT: u16 = 11;
pub(crate) const TEXTURE_RECT_REGION: u16 = 12;
pub(crate) const PRIMITIVE: u16 = 13;
pub(crate) const MSDF_RECT_REGION: u16 = 14;
pub(crate) const LCD_RECT_REGION: u16 = 15;
pub(crate) const BOX: u16 = 16;
pub(crate) const SHADOW: u16 = 17;
pub(crate) const NINE_PATCH: u16 = 18;
pub(crate) const GRADIENT: u16 = 19;
pub(crate) const GLYPH: u16 = 20;
pub(crate) const STYLE_BOX: u16 = 21;

/// Gradient shapes of [`DrawList::gradient`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gradient {
    /// `params`: start point, end point.
    Linear = 0,
    /// `params`: centre, radius.
    Radial = 1,
    /// `params`: centre, start angle (radians).
    Conic = 2,
}

/// Nine-patch axis modes (Godot's `NinePatchRect.AxisStretchMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisMode {
    Stretch = 0,
    Tile = 1,
    TileFit = 2,
}

/// Builds a `draw` blob with Godot's `CanvasItem.draw_*` calls plus luna's box, shadow,
/// nine-patch, gradient and glyph primitives. Set it with [`crate::draw::set_draw`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawList {
    words: Vec<u32>,
}

fn f(x: f32) -> u32 {
    x.to_bits()
}

fn tex(t: Option<Entity>) -> [u32; 2] {
    let bits = t.map_or(0, Entity::to_bits);
    [bits as u32, (bits >> 32) as u32]
}

#[allow(clippy::too_many_arguments)]
impl DrawList {
    pub fn new() -> Self {
        Self::default()
    }

    /// The blob bytes.
    /// Whether no record was added.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn push(&mut self, op: u16, data: impl IntoIterator<Item = u32>) -> &mut Self {
        let at = self.words.len();
        self.words.push(u32::from(op));
        self.words.extend(data);
        let words = (self.words.len() - at - 1) as u32;
        assert!(words <= 0xffff, "a draw record holds at most 65535 words");
        self.words[at] |= words << 16;
        self
    }

    /// Draws what follows in `m` (x axis, y axis, origin) of the node's space; the identity
    /// returns to the node's space (`draw_set_transform_matrix`).
    pub fn set_transform(&mut self, m: [f32; 6]) -> &mut Self {
        self.push(SET_TRANSFORM, m.map(f))
    }

    /// `draw_set_transform`: offset, rotation (radians), scale.
    pub fn set_transform_parts(
        &mut self,
        offset: [f32; 2],
        rotation: f32,
        scale: [f32; 2],
    ) -> &mut Self {
        let (s, c) = rotation.sin_cos();
        self.set_transform([
            c * scale[0],
            s * scale[0],
            -s * scale[1],
            c * scale[1],
            offset[0],
            offset[1],
        ])
    }

    /// `draw_rect`: `rect` is x, y, width, height; `width` < 0 outlines with one pixel.
    pub fn rect(
        &mut self,
        rect: [f32; 4],
        color: [f32; 4],
        filled: bool,
        width: f32,
        aa: bool,
    ) -> &mut Self {
        let data = [rect.map(f), color.map(f)].concat();
        self.push(
            RECT,
            data.into_iter().chain([filled as u32, f(width), aa as u32]),
        )
    }

    /// `draw_line`; `width` < 0 draws a one-pixel line.
    pub fn line(
        &mut self,
        from: [f32; 2],
        to: [f32; 2],
        color: [f32; 4],
        width: f32,
        aa: bool,
    ) -> &mut Self {
        let data = [from.map(f), to.map(f)].concat();
        let data = data
            .into_iter()
            .chain(color.map(f))
            .chain([f(width), aa as u32]);
        self.push(LINE, data)
    }

    /// `draw_dashed_line`.
    pub fn dashed_line(
        &mut self,
        from: [f32; 2],
        to: [f32; 2],
        color: [f32; 4],
        width: f32,
        dash: f32,
        aligned: bool,
        aa: bool,
    ) -> &mut Self {
        let data = [from.map(f), to.map(f)].concat();
        let data = data.into_iter().chain(color.map(f));
        self.push(
            DASHED_LINE,
            data.chain([f(width), f(dash), aligned as u32, aa as u32]),
        )
    }

    fn points_colors(
        &mut self,
        op: u16,
        head: &[u32],
        points: &[[f32; 2]],
        colors: &[[f32; 4]],
        uvs: &[[f32; 2]],
    ) -> &mut Self {
        let counts = [colors.len() as u32, points.len() as u32, uvs.len() as u32];
        let data = head.iter().copied().chain(counts);
        let data = data.chain(colors.iter().flat_map(|c| c.map(f)));
        let data = data.chain(points.iter().flat_map(|p| p.map(f)));
        self.push(op, data.chain(uvs.iter().flat_map(|p| p.map(f))))
    }

    /// `draw_polyline` (one colour) and `draw_polyline_colors` (one per point).
    pub fn polyline(
        &mut self,
        points: &[[f32; 2]],
        colors: &[[f32; 4]],
        width: f32,
        aa: bool,
    ) -> &mut Self {
        self.points_colors(POLYLINE, &[f(width), aa as u32], points, colors, &[])
    }

    /// `draw_multiline` (one colour) and `draw_multiline_colors` (one per segment).
    pub fn multiline(
        &mut self,
        points: &[[f32; 2]],
        colors: &[[f32; 4]],
        width: f32,
        aa: bool,
    ) -> &mut Self {
        self.points_colors(MULTILINE, &[f(width), aa as u32], points, colors, &[])
    }

    /// `draw_polygon` and `draw_colored_polygon`: one colour or one per point; texture
    /// coordinates (0..1 of the texture) per point or none.
    pub fn polygon(
        &mut self,
        points: &[[f32; 2]],
        colors: &[[f32; 4]],
        uvs: &[[f32; 2]],
        texture: Option<Entity>,
    ) -> &mut Self {
        self.points_colors(POLYGON, &tex(texture), points, colors, uvs)
    }

    /// `draw_primitive`: 1 to 4 points (a point, a line, a triangle or a quad).
    pub fn primitive(
        &mut self,
        points: &[[f32; 2]],
        colors: &[[f32; 4]],
        uvs: &[[f32; 2]],
        texture: Option<Entity>,
    ) -> &mut Self {
        self.points_colors(PRIMITIVE, &tex(texture), points, colors, uvs)
    }

    /// `draw_circle`; `width` < 0 outlines with one pixel.
    pub fn circle(
        &mut self,
        center: [f32; 2],
        radius: f32,
        color: [f32; 4],
        filled: bool,
        width: f32,
        aa: bool,
    ) -> &mut Self {
        let data = center
            .map(f)
            .into_iter()
            .chain([f(radius)])
            .chain(color.map(f));
        self.push(CIRCLE, data.chain([filled as u32, f(width), aa as u32]))
    }

    /// `draw_arc`: `point_count` points from `start` to `end` (radians).
    pub fn arc(
        &mut self,
        center: [f32; 2],
        radius: f32,
        start: f32,
        end: f32,
        point_count: u32,
        color: [f32; 4],
        width: f32,
        aa: bool,
    ) -> &mut Self {
        let data = center
            .map(f)
            .into_iter()
            .chain([f(radius), f(start), f(end), point_count]);
        self.push(ARC, data.chain(color.map(f)).chain([f(width), aa as u32]))
    }

    /// `draw_texture`: the whole texture at `position`.
    pub fn texture(
        &mut self,
        texture: Entity,
        position: [f32; 2],
        modulate: [f32; 4],
    ) -> &mut Self {
        let data = tex(Some(texture)).into_iter().chain(position.map(f));
        self.push(TEXTURE, data.chain(modulate.map(f)))
    }

    /// `draw_texture_rect`: negative sizes flip.
    pub fn texture_rect(
        &mut self,
        texture: Entity,
        rect: [f32; 4],
        tile: bool,
        modulate: [f32; 4],
        transpose: bool,
    ) -> &mut Self {
        let data = tex(Some(texture))
            .into_iter()
            .chain(rect.map(f))
            .chain([tile as u32]);
        self.push(
            TEXTURE_RECT,
            data.chain(modulate.map(f)).chain([transpose as u32]),
        )
    }

    /// `draw_texture_rect_region`: `src` in texels; negative sizes flip.
    pub fn texture_rect_region(
        &mut self,
        texture: Entity,
        rect: [f32; 4],
        src: [f32; 4],
        modulate: [f32; 4],
        transpose: bool,
        clip_uv: bool,
    ) -> &mut Self {
        let data = tex(Some(texture))
            .into_iter()
            .chain(rect.map(f))
            .chain(src.map(f));
        let data = data.chain(modulate.map(f));
        self.push(
            TEXTURE_RECT_REGION,
            data.chain([transpose as u32, clip_uv as u32]),
        )
    }

    /// `draw_msdf_texture_rect_region`.
    pub fn msdf_texture_rect_region(
        &mut self,
        texture: Entity,
        rect: [f32; 4],
        src: [f32; 4],
        modulate: [f32; 4],
        outline: f32,
        pixel_range: f32,
        scale: f32,
    ) -> &mut Self {
        let data = tex(Some(texture))
            .into_iter()
            .chain(rect.map(f))
            .chain(src.map(f));
        let data = data.chain(modulate.map(f));
        self.push(
            MSDF_RECT_REGION,
            data.chain([f(outline), f(pixel_range), f(scale)]),
        )
    }

    /// `draw_lcd_texture_rect_region`.
    pub fn lcd_texture_rect_region(
        &mut self,
        texture: Entity,
        rect: [f32; 4],
        src: [f32; 4],
        modulate: [f32; 4],
    ) -> &mut Self {
        let data = tex(Some(texture))
            .into_iter()
            .chain(rect.map(f))
            .chain(src.map(f));
        self.push(LCD_RECT_REGION, data.chain(modulate.map(f)))
    }

    /// A rounded box: corner radii (top-left, top-right, bottom-right, bottom-left), border
    /// widths (left, top, right, bottom; negative = one pixel).
    pub fn rounded_box(
        &mut self,
        rect: [f32; 4],
        radii: [f32; 4],
        borders: [f32; 4],
        fill: [f32; 4],
        border: [f32; 4],
        draw_center: bool,
        aa: bool,
    ) -> &mut Self {
        let data = [rect, radii, borders, fill, border].concat();
        let data = data
            .into_iter()
            .map(f)
            .chain([draw_center as u32, aa as u32]);
        self.push(BOX, data)
    }

    /// A box shadow fading linearly to nothing over `size` outside `rect`.
    pub fn shadow(
        &mut self,
        rect: [f32; 4],
        radii: [f32; 4],
        color: [f32; 4],
        size: f32,
    ) -> &mut Self {
        let data = [rect, radii, color].concat();
        self.push(SHADOW, data.into_iter().map(f).chain([f(size)]))
    }

    /// A nine-patch of texture region `src` over `rect`; margins left, top, right, bottom in
    /// texels.
    pub fn nine_patch(
        &mut self,
        texture: Entity,
        rect: [f32; 4],
        src: [f32; 4],
        margins: [f32; 4],
        modulate: [f32; 4],
        axis: [AxisMode; 2],
        draw_center: bool,
    ) -> &mut Self {
        let data = [rect, src, margins, modulate].concat();
        let data = tex(Some(texture))
            .into_iter()
            .chain(data.into_iter().map(f));
        let axis = [axis[0] as u32, axis[1] as u32];
        self.push(NINE_PATCH, data.chain(axis).chain([draw_center as u32]))
    }

    /// A two-colour gradient over `rect` (see [`Gradient`] for `params`).
    pub fn gradient(
        &mut self,
        shape: Gradient,
        rect: [f32; 4],
        params: [f32; 4],
        from: [f32; 4],
        to: [f32; 4],
    ) -> &mut Self {
        let data = [rect, params, from, to].concat();
        self.push(
            GRADIENT,
            [shape as u32].into_iter().chain(data.into_iter().map(f)),
        )
    }

    /// A grey glyph: the alpha of texture region `src` as coverage of `color`.
    pub fn glyph(
        &mut self,
        texture: Entity,
        rect: [f32; 4],
        src: [f32; 4],
        color: [f32; 4],
    ) -> &mut Self {
        let data = [rect, src, color].concat();
        self.push(
            GLYPH,
            tex(Some(texture))
                .into_iter()
                .chain(data.into_iter().map(f)),
        )
    }

    /// `draw_style_box`: style box entity `style_box` over `rect`; an entity that is no style
    /// box draws nothing.
    pub fn style_box(&mut self, style_box: Entity, rect: [f32; 4]) -> &mut Self {
        let data = tex(Some(style_box)).into_iter().chain(rect.map(f));
        self.push(STYLE_BOX, data)
    }

    /// Appends the records of draw blob `bytes` moved by `offset` (its own transforms are
    /// moved with it); the node's space holds again after them.
    pub fn append_moved(&mut self, bytes: &[u8], offset: [f32; 2]) -> &mut Self {
        let [x, y] = offset;
        self.set_transform([1.0, 0.0, 0.0, 1.0, x, y]);
        for (op, mut data) in records(bytes) {
            if op == SET_TRANSFORM && data.len() == 6 {
                data[4] = f(f32::from_bits(data[4]) + x);
                data[5] = f(f32::from_bits(data[5]) + y);
            }
            self.push(op, data);
        }
        self.set_transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
    }
}

/// The records of a `draw` blob: (op, data words). Stops at the first truncated record.
pub(crate) fn records(bytes: &[u8]) -> Vec<(u16, Vec<u32>)> {
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    let mut out = vec![];
    let mut i = 0;
    while i < words.len() {
        let (op, n) = ((words[i] & 0xffff) as u16, (words[i] >> 16) as usize);
        let Some(data) = words.get(i + 1..i + 1 + n) else {
            log::warn!("a draw blob ends inside a record (op {op}); the rest is not drawn");
            break;
        };
        out.push((op, data.to_vec()));
        i += 1 + n;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_round_trip_and_a_truncated_record_ends_the_list() {
        let mut list = DrawList::new();
        list.line([0.0, 1.0], [2.0, 3.0], [1.0; 4], 2.0, true)
            .set_transform([1.0, 0.0, 0.0, 1.0, 5.0, 6.0]);
        let bytes = list.to_bytes();
        let r = records(&bytes);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].0, r[0].1.len()), (LINE, 10));
        assert_eq!(f32::from_bits(r[0].1[2]), 2.0);
        assert_eq!((r[1].0, f32::from_bits(r[1].1[4])), (SET_TRANSFORM, 5.0));
        assert_eq!(records(&bytes[..bytes.len() - 4]).len(), 1);
    }
}
