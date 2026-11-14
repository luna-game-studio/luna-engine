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
    set_screen_size(ui.registry(), [300.0; 2], 1.0);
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
    set_size(ui.registry(), e, [280.0, 200.0], false).unwrap();
    text::set_text(ui.registry(), e, text);
    ui.step();
    ui.step();
    e
}

/// The drawn images, back to front.
fn images(ui: &mut UiTestApp) -> Vec<UiPrim> {
    let root = screen_root(ui.registry()).unwrap();
    let d = UiDrawData::read(&ui.app.registry, root);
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
    let tex = ui.app.registry.get::<draw::UiTexture>(asset).copied();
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
    rich(
        &mut ui,
        "[img width=8 color=#00ff00 region=0,0,2,2]dot.png[/img]",
    );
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
    assert_eq!(rich_text_parsed_text(ui.registry(), e).unwrap(), "ab");

    import(&mut ui, &root, "late.png", &png(6, 3, [0, 0, 255]));
    ui.step();
    let drawn = images(&mut ui);
    assert_eq!(drawn.len(), 1);
    assert_eq!(size(&drawn[0]), [6.0, 3.0]);
    assert_eq!(rich_text_parsed_text(ui.registry(), e).unwrap(), "a b");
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
    let texture = ui.app.registry.get::<draw::UiTexture>(asset).copied();
    let size = draw::UiTexture {
        width: 10,
        height: 40,
    };
    assert_eq!(texture, Some(size), "drawn from the new texels");
}

#[test]
fn appended_bbcode_finds_images_by_path_too() {
    let (mut ui, root) = app("append");
    import(&mut ui, &root, "dot.png", &png(4, 2, [255, 0, 0]));
    let e = rich(&mut ui, "a");
    rich_text_append(ui.registry(), e, "[img]dot.png[/img]").unwrap();
    ui.step();
    let drawn = images(&mut ui);
    assert_eq!(drawn.len(), 1);
    assert_eq!(size(&drawn[0]), [4.0, 2.0]);
}

/// The content width of `text` in a label, in pixels.
fn width(ui: &mut UiTestApp, text: &str) -> f32 {
    let e = rich(ui, text);
    ui.get::<UiRichTextState>(e).content[0]
}

const INTER: &[u8] = include_bytes!("../../luna-text/tests/fonts/Inter_Regular.woff2");
const OPEN_SANS: &[u8] = include_bytes!("../assets/fonts/OpenSans_SemiBold.woff2");

#[test]
fn a_font_path_shapes_with_the_imported_font() {
    let (mut ui, root) = app("font");
    ui.app.add_module(UiImportModule).unwrap();
    let plain = width(&mut ui, "Hamburgefonstiv");
    import(&mut ui, &root, "fonts/inter.woff2", INTER);
    let inter = width(&mut ui, "[font=fonts/inter.woff2]Hamburgefonstiv[/font]");
    assert_ne!(inter, plain, "another face");
    let named = width(
        &mut ui,
        "[font name=fonts/inter.woff2 s=16]Hamburgefonstiv[/font]",
    );
    assert_eq!(named, inter);
    let missing = width(&mut ui, "[font=fonts/none.ttf]Hamburgefonstiv[/font]");
    assert_eq!(missing, plain, "the current font");
}

#[test]
fn a_font_imported_later_or_again_shapes_the_text_again() {
    let (mut ui, root) = app("font-again");
    ui.app.add_module(UiImportModule).unwrap();
    let plain = width(&mut ui, "Hamburgefonstiv");
    let e = rich(&mut ui, "[font=f.woff2]Hamburgefonstiv[/font]");
    assert_eq!(ui.get::<UiRichTextState>(e).content[0], plain);

    import(&mut ui, &root, "f.woff2", INTER);
    ui.step();
    let inter = ui.get::<UiRichTextState>(e).content[0];
    assert_ne!(inter, plain, "imported");

    import(&mut ui, &root, "f.woff2", OPEN_SANS);
    ui.step();
    ui.step();
    assert_eq!(
        ui.get::<UiRichTextState>(e).content[0],
        plain,
        "imported again"
    );
}

#[test]
fn a_file_that_is_no_font_fails_its_import() {
    let (mut ui, root) = app("bad-font");
    ui.app.add_module(UiImportModule).unwrap();
    std::fs::write(root.join("bad.ttf"), "not a font").unwrap();
    let err = ui.app.invoke("asset.import", json!({ "path": "bad.ttf" }));
    assert!(
        matches!(err, Err(luna_app::CapError::InvalidArgs(_))),
        "{err:?}"
    );
}

#[test]
fn the_import_module_keeps_the_module_contract_and_documents_its_importer() {
    let make = || {
        let (mut ui, _) = app("contract");
        ui.app.add_module(UiImportModule).unwrap();
        ui.app
    };
    luna_app::testing::check_module(make, UI_IMPORT).unwrap();
    luna_app::testing::check_docs(make, UI_IMPORT).unwrap();
}
