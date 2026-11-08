//! SVG-in-OpenType glyphs rendered with resvg.

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Node, Options, Tree};
use skrifa::GlyphId;
use skrifa::raw::{FontRef, TableProvider};

use super::{GlyphImage, ImageFormat, snap};

/// Largest canvas rendered, against malformed fonts.
const MAX_PIXELS: f32 = 4096.0 * 4096.0;

/// Renders the `glyphN` element of the glyph's SVG document. `device` maps font units (y up)
/// to pixels (y down) as for COLR glyphs: `[xx, xy, yx, yy, dx, dy]`, x' = xx·x + xy·y + dx.
/// `None` when the font has no SVG version of the glyph.
pub(super) fn rasterize(font: &FontRef, glyph: GlyphId, device: [f32; 6]) -> Option<GlyphImage> {
    let document = font.svg().ok()?.glyph_data(glyph).ok()??;
    let tree = Tree::from_data(document, &Options::default()).ok()?;
    let node = tree.node_by_id(&format!("glyph{}", glyph.to_u32()))?;
    // SVG user units are font units with y down.
    let [xx, xy, yx, yy, dx, dy] = device;
    let to_pixels = Transform::from_row(xx, yx, -xy, -yy, dx, dy);
    let bounds = node.abs_layer_bounding_box()?.transform(to_pixels)?;
    let (left, top) = (snap(bounds.left()).floor(), snap(bounds.top()).floor());
    let (w, h) = (
        snap(bounds.right()).ceil() - left,
        snap(bounds.bottom()).ceil() - top,
    );
    if w <= 0.0 || h <= 0.0 || w * h > MAX_PIXELS {
        return None;
    }
    let mut pixmap = Pixmap::new(w as u32, h as u32)?;
    // resvg draws the node with its own transform and the root transform given; the node's
    // ancestors come back in, and the bounds origin it subtracts is added again.
    let local = match node {
        Node::Group(group) => group.transform(),
        _ => Transform::identity(),
    };
    let ancestors = node.abs_transform().pre_concat(local.invert()?);
    let bbox = node.abs_layer_bounding_box()?;
    let root = Transform::from_translate(-left, -top)
        .pre_concat(to_pixels)
        .pre_concat(ancestors)
        .pre_translate(bbox.x(), bbox.y());
    resvg::render_node(node, root, &mut pixmap.as_mut())?;
    Some(GlyphImage {
        format: ImageFormat::Color,
        width: w as u32,
        height: h as u32,
        data: pixmap.take(),
        left,
        top,
        scale: 1.0,
    })
}
