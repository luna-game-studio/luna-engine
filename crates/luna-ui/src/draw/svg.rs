//! SVG textures rasterised with resvg.

use luna_renderer::UiImage;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

/// `svg` drawn into `width` × `height` texels, straight alpha; `None` when it does not parse.
pub(crate) fn rasterize(svg: &[u8], width: u32, height: u32) -> Option<UiImage> {
    let tree = Tree::from_data(svg, &Options::default()).ok()?;
    let mut pixmap = Pixmap::new(width, height)?;
    let size = tree.size();
    let fit = Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    resvg::render(&tree, fit, &mut pixmap.as_mut());
    let mut rgba = pixmap.take();
    // tiny-skia's pixels are premultiplied.
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Some(UiImage {
        width,
        height,
        rgba,
    })
}
