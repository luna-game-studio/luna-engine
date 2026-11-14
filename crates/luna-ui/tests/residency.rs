//! What the UI shows stays loaded and comes back when it was not: fonts named only by
//! fallbacks, theme items and script packs, and the images and fonts rich text names by path,
//! are in use; a stub the UI finds draws its placeholder until it loads again; an unloaded
//! font leaves the font database. Null backends; the tests move the clock of `luna.resource`
//! and never sleep.
#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use luna_ecs::Entity;
use luna_renderer::{Backend, RenderImportModule, RendererConfig, RendererModule, Target};
use luna_resource::{ResourceModule, advance_clock};
use luna_scene::{ASSETS, Asset, AssetSettings, AssetsModule, SceneModule};
use luna_ui::style::ThemeValue;
use luna_ui::testing::UiTestApp;
use luna_ui::text::*;
use luna_ui::*;
use serde_json::json;

const INTER: &[u8] = include_bytes!("../../luna-text/tests/fonts/Inter_Regular.woff2");

/// The UI harness drawing a 300 × 300 screen on `backend` over a fresh project named after
/// `test`, which imports images and fonts; the watch system is off.
fn app(test: &str, backend: Backend) -> (UiTestApp, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("ui-residency-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut ui = UiTestApp::new();
    let renderer = RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 300,
            height: 300,
        },
        backend,
        ..RendererConfig::default()
    });
    ui.app.add_module(ResourceModule::default()).unwrap();
    ui.app.add_module(renderer).unwrap();
    ui.app.add_module(SceneModule).unwrap();
    ui.app
        .add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    ui.app.add_module(RenderImportModule).unwrap();
    ui.app.add_module(UiImportModule).unwrap();
    let s = ui.app.registry.find_singleton(ASSETS).unwrap();
    ui.app
        .registry
        .get_mut::<AssetSettings>(s)
        .unwrap()
        .watch_ms = 0;
    set_screen_size(ui.registry(), [300.0; 2], 1.0);
    (ui, root)
}

/// Writes `bytes` as the project file `path` and imports it; returns the asset.
fn import(ui: &mut UiTestApp, root: &Path, path: &str, bytes: &[u8]) -> Entity {
    std::fs::write(root.join(path), bytes).unwrap();
    let out = ui.app.invoke("asset.import", json!({ "path": path }));
    Entity::from_bits(out.unwrap()["asset"].as_u64().unwrap()).unwrap()
}

/// Moves the clock `ms` ahead and runs a frame, which sweeps once a second passed since the
/// last sweep; an import nothing used for 10 s goes then.
fn after(ui: &mut UiTestApp, ms: u64) {
    advance_clock(&ui.app.registry, ms);
    ui.step();
}

fn state(ui: &UiTestApp, asset: Entity) -> u32 {
    ui.app.registry.get::<Asset>(asset).unwrap().state
}

#[test]
fn a_font_named_only_as_a_fallback_or_by_a_theme_item_stays_loaded() {
    let (mut ui, root) = app("named-fonts", Backend::Null);
    let paths = ["fallback.woff2", "item.woff2", "own.woff2", "unused.woff2"];
    let [fallback, item, own, unused] = paths.map(|p| import(&mut ui, &root, p, INTER));
    // A font of the game's, a theme and a node naming them in the UI's blobs.
    let font = spawn_font(ui.registry(), INTER.to_vec());
    set_fallbacks(ui.registry(), font, &[fallback]);
    let theme = style::spawn_theme(ui.registry());
    let value = ThemeValue::Font(Some(item));
    style::set_item(ui.registry(), theme, "font", "Label", value).unwrap();
    let node = ui.spawn("label", ui.root);
    style::set_override(ui.registry(), node, "font", ThemeValue::Font(Some(own))).unwrap();

    after(&mut ui, 11_000);
    after(&mut ui, 11_000);
    let states = [fallback, item, own, unused].map(|f| state(&ui, f));
    let (ready, gone) = (Asset::READY, Asset::UNLOADED);
    assert_eq!(states, [ready, ready, ready, gone]);
}

#[test]
fn a_script_fallback_font_stays_loaded() {
    let (mut ui, root) = app("script-pack", Backend::Null);
    let thai = include_bytes!("../../luna-text/tests/fonts/NotoSansThai_Regular.woff2");
    let pack = import(&mut ui, &root, "thai.woff2", thai);
    let other = import(&mut ui, &root, "other.woff2", INTER);
    // Any text of the script uses it, and nothing names it.
    set_scripts(ui.registry(), pack, &[*b"Thai"]);

    after(&mut ui, 11_000);
    after(&mut ui, 11_000);
    assert_eq!(state(&ui, pack), Asset::READY);
    assert_eq!(state(&ui, other), Asset::UNLOADED, "a font nothing uses");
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

/// A BBCode rich text label of 280 × 200 showing `text`, after two frames.
fn rich(ui: &mut UiTestApp, text: &str) -> Entity {
    let e = ui.spawn("rich_text_label", ui.root);
    ui.get_mut::<UiRichText>(e).bbcode = true;
    set_size(ui.registry(), e, [280.0, 200.0], false).unwrap();
    text::set_text(ui.registry(), e, text);
    ui.step();
    ui.step();
    e
}

#[test]
fn rich_text_holds_the_images_and_fonts_its_text_names() {
    let (mut ui, root) = app("rich-holds", Backend::Null);
    let image = import(&mut ui, &root, "dot.png", &png(4, 2, [255, 0, 0]));
    let font = import(&mut ui, &root, "f.woff2", INTER);
    let label = rich(&mut ui, "[img]dot.png[/img] [font=f.woff2]in Inter[/font]");

    after(&mut ui, 11_000);
    after(&mut ui, 11_000);
    assert_eq!([image, font].map(|a| state(&ui, a)), [Asset::READY; 2]);

    ui.registry().despawn(label);
    after(&mut ui, 1_000);
    assert_eq!(
        [image, font].map(|a| state(&ui, a)),
        [Asset::READY; 2],
        "warm for the idle time"
    );
    after(&mut ui, 10_000);
    assert_eq!([image, font].map(|a| state(&ui, a)), [Asset::UNLOADED; 2]);
}

/// The images drawn on the screen, back to front.
fn images(ui: &mut UiTestApp) -> Vec<luna_renderer::UiPrim> {
    let root = screen_root(ui.registry()).unwrap();
    let d = luna_renderer::UiDrawData::read(&ui.app.registry, root);
    let image = luna_renderer::PrimKind::Image as u32;
    (d.order.iter().map(|&i| d.prims[i as usize]))
        .filter(|p| p.kind_flags & 0xff == image)
        .collect()
}

/// The entries and bytes `consumer` holds in the VRAM cache.
fn held(ui: &mut UiTestApp, consumer: &str) -> (u64, u64) {
    let s = ui.app.invoke("resource.stats", json!({})).unwrap();
    let c = &s["vram"]["consumers"][consumer];
    let n = |k: &str| c[k].as_u64().unwrap_or(0);
    (n("entries"), n("bytes"))
}

#[test]
fn rich_text_naming_a_stub_shows_it_once_it_reloads() {
    let (mut ui, root) = app("rich-stub", Backend::NullExtended);
    let image = import(&mut ui, &root, "dot.png", &png(4, 2, [0, 0, 255]));
    after(&mut ui, 11_000);
    assert_eq!(state(&ui, image), Asset::UNLOADED);

    let label = rich(&mut ui, "a[img]dot.png[/img]b");
    let parsed = rich_text_parsed_text(ui.registry(), label).unwrap();
    assert_eq!(parsed, "a b", "the image is found, not missing");
    assert_eq!(state(&ui, image), Asset::UNLOADED, "a parse loads nothing");
    let drawn = images(&mut ui);
    assert_eq!(drawn.len(), 1);
    assert_eq!(
        [drawn[0].rect[2], drawn[0].rect[3]],
        [4.0, 2.0],
        "at its size"
    );

    after(&mut ui, 1_000);
    assert_eq!(state(&ui, image), Asset::READY, "the label holds it");
    ui.step();
    assert_eq!(images(&mut ui).len(), 1);
    assert_eq!(
        held(&mut ui, "luna-renderer.textures").0,
        1,
        "shown from its texels"
    );
}

#[test]
fn a_rich_text_image_keeps_no_copy_of_its_texels() {
    let (mut ui, root) = app("no-copy", Backend::NullExtended);
    let image = import(&mut ui, &root, "dot.png", &png(4, 2, [0, 255, 0]));
    rich(&mut ui, "[img]dot.png[/img]");
    let texture = ui.app.registry.get::<draw::UiTexture>(image).copied();
    let size = draw::UiTexture {
        width: 4,
        height: 2,
    };
    assert_eq!(texture, Some(size));
    let copy = ui.app.registry.blob_id(draw::PIXELS_BLOB);
    let copy = copy.and_then(|b| ui.app.registry.blob(image, b));
    assert_eq!(copy, None, "no luna-ui::pixels on the asset");
    assert_eq!(images(&mut ui).len(), 1);
    // The renderer's copy of the `Texture` (4 x 2 with its mips) is the one the UI samples.
    assert_eq!(held(&mut ui, "luna-renderer.textures"), (1, 44));
    assert_eq!(held(&mut ui, "luna-ui.textures"), (0, 0));
}

#[test]
fn an_image_whose_texture_is_unloaded_draws_the_transparent_placeholder() {
    for backend in [Backend::Null, Backend::NullExtended] {
        let (mut ui, root) = app(&format!("placeholder-{backend:?}"), backend);
        let image = import(&mut ui, &root, "dot.png", &png(4, 2, [255, 0, 0]));
        after(&mut ui, 11_000);
        assert_eq!(state(&ui, image), Asset::UNLOADED);
        // Code draws the stub it kept, as a game draws a texture it holds.
        let size = draw::UiTexture {
            width: 4,
            height: 2,
        };
        ui.app.registry.insert(image, (size,));
        let mut list = draw::DrawList::new();
        list.texture_rect(image, [0.0, 0.0, 4.0, 2.0], false, [1.0; 4], false);
        let node = ui.spawn("control", ui.root);
        assert!(draw::set_draw(ui.registry(), node, &list));
        ui.step();
        let what = format!("{backend:?}");
        assert_eq!(images(&mut ui).len(), 1, "{what}");
        let copies = ["luna-ui.textures", "luna-renderer.textures"];
        let held_by = |ui: &mut UiTestApp| copies.map(|c| held(ui, c).0);
        assert_eq!(held_by(&mut ui), [0, 0], "{what}: no texels to draw");

        after(&mut ui, 1_000);
        assert_eq!(state(&ui, image), Asset::READY, "{what}: the node holds it");
        ui.step();
        let shown = match backend {
            Backend::Null => [1, 0],
            _ => [0, 1],
        };
        assert_eq!(held_by(&mut ui), shown, "{what}: drawn from its texels");
    }
}

#[test]
fn an_unloaded_font_leaves_the_font_db_and_its_labels_draw_the_built_in_face_until_it_returns() {
    let (mut ui, root) = app("font-unload", Backend::Null);
    let width = |ui: &UiTestApp, e| ui.get::<UiRichTextState>(e).content[0];
    let label = rich(&mut ui, "Hamburgefonstiv");
    let plain = width(&ui, label);
    let font = import(&mut ui, &root, "f.woff2", INTER);
    let label = rich(&mut ui, "[font=f.woff2]Hamburgefonstiv[/font]");
    let inter = width(&ui, label);
    assert_ne!(inter, plain);
    let loaded = font_data_bytes(ui.registry()).unwrap();
    ui.registry().despawn(label);

    after(&mut ui, 11_000);
    after(&mut ui, 11_000);
    assert_eq!(state(&ui, font), Asset::UNLOADED);
    // The FontDb holds the decompressed file.
    let mut db = luna_text::FontDb::new();
    db.load(INTER.to_vec()).unwrap();
    let unloaded = font_data_bytes(ui.registry()).unwrap();
    assert_eq!(loaded - unloaded, db.data_bytes(), "Inter left the FontDb");

    let label = rich(&mut ui, "[font=f.woff2]Hamburgefonstiv[/font]");
    assert_eq!(
        width(&ui, label),
        plain,
        "the built-in face while it is a stub"
    );
    after(&mut ui, 1_000);
    assert_eq!(state(&ui, font), Asset::READY, "the label holds it");
    ui.step();
    assert_eq!(width(&ui, label), inter, "its own face again");
    assert_eq!(font_data_bytes(ui.registry()).unwrap(), loaded);
}
