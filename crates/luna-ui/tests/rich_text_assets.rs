//! Rich text images and fonts by asset path: `[img]` draws the imported texture with its size,
//! region and colour options, `[font=…]` and `[font name=…]` shape with the imported font, both
//! follow the asset when it is imported later or again, and a missing asset adds nothing.
#![cfg(not(target_arch = "wasm32"))]

use std::path::PathBuf;

use luna_ecs::Entity;
use luna_renderer::{
    Backend, PrimKind, RenderImportModule, RendererConfig, RendererModule, Target, UiDrawData,
    UiPrim, unpack_color,
};
use luna_scene::{AssetsModule, SceneModule};
use luna_ui::testing::UiTestApp;
use luna_ui::*;
use serde_json::json;

/// A UI test app drawing a 300 × 300 screen that imports PNG images and fonts from a fresh
/// directory named after `test`.
fn app(test: &str) -> (UiTestApp, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("rich-assets-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut ui = UiTestApp::new();
    let renderer = RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 300,
            height: 300,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    ui.app.add_module(renderer).unwrap();
    ui.app.add_module(SceneModule).unwrap();
    ui.app
        .add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    ui.app.add_module(RenderImportModule).unwrap();
    set_screen_size(ui.world(), [300.0; 2], 1.0);
    (ui, root)
}

/// A `width` × `height` PNG of one opaque colour.
fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    let pixels: Vec<u8> = (0..width * height).flat_map(|_| rgb).collect();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    file
}

/// Writes `bytes` as `path` below `root` and imports it; returns the asset.
fn import(ui: &mut UiTestApp, root: &std::path::Path, path: &str, bytes: &[u8]) -> Entity {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, bytes).unwrap();
    let out = ui
        .app
        .invoke("asset.import", json!({ "path": path }))
        .unwrap();
    Entity::from_bits(out["asset"].as_u64().unwrap()).unwrap()
}

/// A BBCode rich text label filling 280 × 200 of the screen, after two frames.
fn rich(ui: &mut UiTestApp, text: &str) -> Entity {
    let root = ui.root;
    let e = ui.spawn("rich_text_label", root);
    ui.get_mut::<UiRichText>(e).bbcode = true;
    set_size(ui.world(), e, [280.0, 200.0], false).unwrap();
    text::set_text(ui.world(), e, text);
    ui.step();
    ui.step();
    e
}

/// The drawn images, back to front.
fn images(ui: &mut UiTestApp) -> Vec<UiPrim> {
    let root = screen_root(ui.world()).unwrap();
    let d = UiDrawData::read(&ui.app.world, root);
    (d.order.iter().map(|&i| d.prims[i as usize]))
        .filter(|p| p.kind_flags & 0xff == PrimKind::Image as u32)
        .collect()
}

fn size(p: &UiPrim) -> [f32; 2] {
    [p.rect[2], p.rect[3]]
}

#[test]
fn an_image_path_draws_the_imported_texture_at_its_size() {
    let (mut ui, root) = app("image");
    let asset = import(&mut ui, &root, "icons/dot.png", &png(4, 2, [255, 0, 0]));
    rich(&mut ui, "a[img]icons/dot.png[/img]b");
    let drawn = images(&mut ui);
    assert_eq!(drawn.len(), 1);
    assert_eq!(size(&drawn[0]), [4.0, 2.0]);
    let tex = ui.app.world.get::<draw::UiTexture>(asset).copied();
    assert_eq!(
        tex,
        Some(draw::UiTexture {
            width: 4,
            height: 2
        })
    );
}

#[test]
fn image_options_size_colour_and_cut_the_imported_texture() {
    let (mut ui, root) = app("options");
    import(&mut ui, &root, "dot.png", &png(4, 2, [255, 255, 255]));
    rich(&mut ui, "[img width=8 color=#00ff00 region=0,0,2,2]dot.png[/img]");
    let drawn = images(&mut ui);
    assert_eq!(drawn.len(), 1);
    assert_eq!(size(&drawn[0]), [8.0, 8.0]);
    assert_eq!(unpack_color(drawn[0].c0), [0.0, 1.0, 0.0, 1.0]);
}

#[test]
fn an_image_imported_after_the_text_appears() {
    let (mut ui, root) = app("later");
    let e = rich(&mut ui, "a[img]late.png[/img]b");
    assert!(images(&mut ui).is_empty(), "nothing to draw yet");
    assert_eq!(rich_text_parsed_text(ui.world(), e).unwrap(), "ab");

    import(&mut ui, &root, "late.png", &png(6, 3, [0, 0, 255]));
    ui.step();
    let drawn = images(&mut ui);
    assert_eq!(drawn.len(), 1);
    assert_eq!(size(&drawn[0]), [6.0, 3.0]);
    assert_eq!(rich_text_parsed_text(ui.world(), e).unwrap(), "a b");
}

#[test]
fn an_image_imported_again_draws_at_its_new_size() {
    let (mut ui, root) = app("again");
    import(&mut ui, &root, "dot.png", &png(4, 2, [255, 0, 0]));
    let e = rich(&mut ui, "[img]dot.png[/img]");
    let before = ui.get::<UiRichTextState>(e).content;

    let asset = import(&mut ui, &root, "dot.png", &png(10, 40, [0, 255, 0]));
    ui.step();
    let drawn = images(&mut ui);
    assert_eq!(drawn.len(), 1);
    assert_eq!(size(&drawn[0]), [10.0, 40.0]);
    let after = ui.get::<UiRichTextState>(e).content;
    assert!(after[1] > before[1], "laid out again: {before:?} {after:?}");
    let blob = ui.app.world.blob_id(draw::PIXELS_BLOB).unwrap();
    let pixels = ui.app.world.blob(asset, blob).unwrap();
    assert_eq!(&pixels[..4], [0, 255, 0, 255], "the new pixels");
}
