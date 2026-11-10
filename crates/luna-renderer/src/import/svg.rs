//! The `.svg` importer: the document rasterized with resvg into a texture.

use luna_abi::status;
use luna_app::ApiCall;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

use super::{SvgImport, set_texture, settings, source};

pub(super) fn import_svg(call: &mut ApiCall) -> i32 {
    let (w, asset, bytes, with) = match source(call) {
        Ok(s) => s,
        Err(s) => return s,
    };
    let Ok(tree) = Tree::from_data(&bytes, &Options::default()) else {
        return status::INVALID;
    };
    let s = settings::<SvgImport>(w, with);
    let size = tree.size();
    let (dw, dh) = (size.width(), size.height());
    let scaled = |n: u32, by: f32| ((n as f32 * by).round() as u32).max(1);
    let (width, height) = match (s.width, s.height) {
        (0, 0) => (dw.ceil() as u32, dh.ceil() as u32),
        (x, 0) => (x, scaled(x, dh / dw)),
        (0, y) => (scaled(y, dw / dh), y),
        (x, y) => (x, y),
    };
    let Some(mut pixmap) = Pixmap::new(width, height) else {
        return status::INVALID;
    };
    let fit = Transform::from_scale(width as f32 / dw, height as f32 / dh);
    resvg::render(&tree, fit, &mut pixmap.as_mut());
    let mut rgba = pixmap.take();
    // tiny-skia's pixels are premultiplied.
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    set_texture(w, asset, width, height, rgba);
    status::OK
}
