//! Drawing on the null backend: what `luna.ui` publishes on its root entities, what the
//! renderer uploads and records.

use std::mem::discriminant;

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{
    Backend, RendererConfig, RendererModule, Target, UI_BATCHES_BLOB, UiBlend, UiDrawData,
    UiDrawList, unpack_color,
};
use luna_ui::draw::*;
use luna_ui::*;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 64,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [64.0; 2], 1.0);
    app
}

fn node(app: &mut App, parent: Option<Entity>, list: &DrawList) -> Entity {
    let parent = parent.or_else(|| screen_root(&mut app.registry));
    let e = spawn(&mut app.registry, "control", parent).unwrap();
    set_draw(&mut app.registry, e, list);
    e
}

fn rect(color: [f32; 4]) -> DrawList {
    let mut l = DrawList::new();
    l.rect([0.0, 0.0, 4.0, 4.0], color, true, -1.0, false);
    l
}

/// The screen root's published draw list.
fn ui(app: &mut App) -> UiDrawData {
    let root = screen_root(&mut app.registry).unwrap();
    UiDrawData::read(&app.registry, root)
}

fn stats(app: &App) -> UiDrawStats {
    luna_ui::draw_stats(&app.registry).unwrap()
}

fn render_stats(app: &App) -> Value {
    let r = luna_renderer::renderer_handle(&app.registry).unwrap();
    r.with(|r| r.stats()).unwrap()
}

/// Bytes of UI draw data the renderer uploaded in the last frame.
fn uploaded(app: &App) -> u64 {
    render_stats(app)["ui_uploaded_bytes"].as_u64().unwrap()
}

/// Draws the last frame's `ui` pass recorded.
fn draws(app: &App) -> u64 {
    render_stats(app)["ui_draws"].as_u64().unwrap()
}

/// The fill colours of the drawn primitives, back to front, as their red channel.
fn reds(app: &mut App) -> Vec<f32> {
    let ui = ui(app);
    ui.order
        .iter()
        .map(|&i| unpack_color(ui.prims[i as usize].c0)[0])
        .collect()
}

fn ui_commands(app: &App) -> Vec<luna_rhi::Command> {
    let r = luna_renderer::renderer_handle(&app.registry).unwrap();
    r.with(|r| r.last_commands().to_vec()).unwrap()
}

#[test]
fn one_and_ten_thousand_nodes_record_the_same_commands() {
    let shapes = |n: usize| {
        let mut app = app();
        for i in 0..n {
            node(&mut app, None, &rect([i as f32 / n as f32, 0.5, 0.5, 1.0]));
        }
        app.update();
        assert_eq!(stats(&app).drawn_nodes as usize, n);
        ui_commands(&app)
            .iter()
            .map(discriminant)
            .collect::<Vec<_>>()
    };
    assert_eq!(shapes(1), shapes(10_000));
}

#[test]
fn an_unchanged_frame_paints_nothing_and_uploads_nothing() {
    let mut app = app();
    for _ in 0..3 {
        node(&mut app, None, &rect([1.0; 4]));
    }
    app.update();
    let first = uploaded(&app);
    assert!(first > 0);
    assert_eq!(stats(&app).painted_nodes, 3);
    app.update();
    assert_eq!(uploaded(&app), 0);
    assert_eq!(stats(&app).painted_nodes, 0);
    assert_eq!(draws(&app), 1, "still drawn");
}

#[test]
fn changing_one_node_uploads_only_its_primitives() {
    let mut app = app();
    let nodes: Vec<Entity> = (0..100)
        .map(|_| node(&mut app, None, &rect([1.0; 4])))
        .collect();
    app.update();
    set_draw(&mut app.registry, nodes[40], &rect([0.5, 0.5, 0.5, 1.0]));
    app.update();
    assert_eq!(stats(&app).painted_nodes, 1);
    assert_eq!(uploaded(&app), 96, "one primitive");
}

#[test]
fn nodes_draw_in_tree_order_children_after_parents_and_behind_children_before() {
    let mut app = app();
    let a = node(&mut app, None, &rect([0.1, 0.0, 0.0, 1.0]));
    node(&mut app, Some(a), &rect([0.2, 0.0, 0.0, 1.0]));
    let behind = node(&mut app, Some(a), &rect([0.3, 0.0, 0.0, 1.0]));
    app.registry
        .get_mut::<UiCanvas>(behind)
        .unwrap()
        .show_behind_parent = true;
    node(&mut app, None, &rect([0.4, 0.0, 0.0, 1.0]));
    app.update();
    let r: Vec<f32> = reds(&mut app).iter().map(|x| (x * 10.0).round()).collect();
    assert_eq!(r, [3.0, 1.0, 2.0, 4.0]);
}

#[test]
fn moving_a_node_before_its_sibling_redraws_in_the_new_order() {
    let mut app = app();
    let a = node(&mut app, None, &rect([0.1, 0.0, 0.0, 1.0]));
    let b = node(&mut app, None, &rect([0.2, 0.0, 0.0, 1.0]));
    app.update();
    app.registry.move_before(b, a).unwrap();
    app.update();
    let r: Vec<f32> = reds(&mut app).iter().map(|x| (x * 10.0).round()).collect();
    assert_eq!(r, [2.0, 1.0]);
}

#[test]
fn z_index_sorts_into_buckets_and_relative_z_adds_the_parents() {
    let mut app = app();
    let a = node(&mut app, None, &rect([0.1, 0.0, 0.0, 1.0]));
    app.registry.get_mut::<UiCanvas>(a).unwrap().z_index = 2;
    let child = node(&mut app, Some(a), &rect([0.2, 0.0, 0.0, 1.0]));
    app.registry.get_mut::<UiCanvas>(child).unwrap().z_index = -1; // 2 - 1 = 1
    let b = node(&mut app, None, &rect([0.3, 0.0, 0.0, 1.0])); // z 0
    let absolute = node(&mut app, Some(a), &rect([0.4, 0.0, 0.0, 1.0]));
    let c = app.registry.get_mut::<UiCanvas>(absolute).unwrap();
    (c.z_index, c.z_relative) = (-5, false);
    let _ = b;
    app.update();
    let r: Vec<f32> = reds(&mut app).iter().map(|x| (x * 10.0).round()).collect();
    assert_eq!(r, [4.0, 3.0, 2.0, 1.0]);
}

#[test]
fn hidden_nodes_and_nearly_transparent_subtrees_are_not_drawn() {
    let mut app = app();
    let hidden = node(&mut app, None, &rect([0.1, 0.0, 0.0, 1.0]));
    node(&mut app, Some(hidden), &rect([0.2, 0.0, 0.0, 1.0]));
    app.registry.get_mut::<UiCanvas>(hidden).unwrap().visible = false;
    let faint = node(&mut app, None, &rect([0.3, 0.0, 0.0, 1.0]));
    node(&mut app, Some(faint), &rect([0.4, 0.0, 0.0, 1.0]));
    app.registry.insert(
        faint,
        (UiModulate {
            color: [1.0, 1.0, 1.0, 0.005],
            self_color: [1.0; 4],
        },),
    );
    node(&mut app, None, &rect([0.5, 0.0, 0.0, 1.0]));
    app.update();
    let r: Vec<f32> = reds(&mut app).iter().map(|x| (x * 10.0).round()).collect();
    assert_eq!(r, [5.0]);
}

#[test]
fn batches_break_on_blend_mode_changes_not_per_node() {
    let mut app = app();
    let add = app.registry.spawn((UiMaterial { blend: BLEND_ADD },));
    for _ in 0..3 {
        node(&mut app, None, &rect([1.0; 4]));
    }
    let added = node(&mut app, None, &rect([1.0; 4]));
    app.registry.get_mut::<UiCanvas>(added).unwrap().material = Some(add);
    node(&mut app, None, &rect([1.0; 4]));
    app.update();
    let blends: Vec<(u32, u32)> = ui(&mut app)
        .batches
        .iter()
        .map(|b| (b.blend, b.count))
        .collect();
    let (mix, add) = (UiBlend::Mix as u32, UiBlend::Add as u32);
    assert_eq!(blends, [(mix, 3), (add, 1), (mix, 1)]);
}

#[test]
fn a_ninth_loose_texture_starts_a_new_batch_but_atlas_images_share_one() {
    let mut app = app();
    let mut l = DrawList::new();
    for i in 0..9 {
        // Larger than the atlas takes: each is a texture of its own.
        let t = spawn_texture(&mut app.registry, 300, 1, vec![i; 300 * 4]);
        l.texture(t, [0.0, 0.0], [1.0; 4]);
    }
    for i in 0..20 {
        let t = spawn_texture(&mut app.registry, 4, 4, vec![i; 64]);
        l.texture(t, [0.0, 0.0], [1.0; 4]);
    }
    node(&mut app, None, &l);
    app.update();
    let counts: Vec<u32> = ui(&mut app).batches.iter().map(|b| b.count).collect();
    assert_eq!(
        counts,
        [8, 21],
        "8 loose; then the 9th with 20 images from one atlas page"
    );
    assert_eq!(
        (stats(&app).atlas_pages, stats(&app).loose_textures),
        (1, 9)
    );
}

#[test]
fn nested_axis_aligned_clips_merge_into_one_entry() {
    let mut app = app();
    let outer = node(&mut app, None, &DrawList::new());
    let p = app.registry.get_mut::<UiPlace>(outer).unwrap();
    p.offsets = [10.0, 10.0, 50.0, 50.0];
    let inner = node(&mut app, Some(outer), &DrawList::new());
    app.registry.get_mut::<UiPlace>(inner).unwrap().offsets = [20.0, -5.0, 60.0, 20.0];
    let leaf = node(&mut app, Some(inner), &rect([1.0; 4]));
    for e in [outer, inner] {
        app.registry.get_mut::<UiCanvas>(e).unwrap().clip_contents = true;
    }
    app.update();
    let ui = ui(&mut app);
    let x = ui.xforms[ui.prims[ui.order[0] as usize].xform as usize];
    let clip = ui.clips[x.clip as usize];
    // Outer covers (10, 10)..(50, 50); inner (30, 5)..(70, 30) in root space.
    assert_eq!(
        (clip.origin, clip.size, clip.parent),
        ([-30.0, -10.0], [20.0, 20.0], 0)
    );
    let _ = leaf;
}

#[test]
fn snapping_rounds_node_origins_to_physical_pixels() {
    let mut app = app();
    let e = node(&mut app, None, &rect([1.0; 4]));
    app.registry.get_mut::<UiPlace>(e).unwrap().offsets = [10.4, 3.6, 20.0, 20.0];
    app.update();
    let ui = ui(&mut app);
    assert_eq!(ui.xforms[0].origin, [10.0, 4.0]);
}

#[test]
fn modulate_multiplies_the_nodes_entry_and_self_modulate_only_its_own() {
    let mut app = app();
    let parent = node(&mut app, None, &rect([1.0; 4]));
    let child = node(&mut app, Some(parent), &rect([1.0; 4]));
    app.registry.insert(
        parent,
        (UiModulate {
            color: [0.5, 1.0, 1.0, 1.0],
            self_color: [1.0, 0.5, 1.0, 1.0],
        },),
    );
    app.update();
    let ui = ui(&mut app);
    let m = |i: usize| ui.xforms[ui.prims[ui.order[i] as usize].xform as usize].modulate;
    assert_eq!((m(0), m(1)), ([0.5, 0.5, 1.0, 1.0], [0.5, 1.0, 1.0, 1.0]));
    let _ = child;
}

#[test]
fn a_despawned_node_is_no_longer_drawn_and_a_texture_change_repaints_its_users() {
    let mut app = app();
    let t = spawn_texture(&mut app.registry, 2, 2, vec![255; 16]);
    let mut l = DrawList::new();
    l.texture(t, [0.0, 0.0], [1.0; 4]);
    let user = node(&mut app, None, &l);
    let gone = node(&mut app, None, &rect([1.0; 4]));
    app.update();
    assert_eq!(stats(&app).drawn_nodes, 2);
    app.registry.despawn(gone);
    app.registry.get_mut::<UiTexture>(t).unwrap().width = 1;
    let pixels = app.registry.blob_id(PIXELS_BLOB).unwrap();
    app.registry.set_blob(t, pixels, vec![0u8; 8]);
    app.update();
    assert_eq!(stats(&app).drawn_nodes, 1);
    assert_eq!(
        stats(&app).painted_nodes,
        2,
        "the despawned node and the texture's user"
    );
    let ui = ui(&mut app);
    assert_eq!(ui.prims[ui.order[0] as usize].p1[2], 1.0, "the new width");
    let _ = user;
}

#[test]
fn changing_a_labels_text_repaints_only_that_label_and_uploads_only_new_glyphs() {
    use luna_ui::text::*;
    let mut app = app();
    let root = screen_root(&mut app.registry);
    // Above 20 px glyphs sit on whole pixels: one raster per glyph.
    let settings = app.registry.spawn((UiLabelSettings {
        font_size: 24.0,
        ..UiLabelSettings::default()
    },));
    let labels: Vec<Entity> = ["aaa", "bbb"]
        .map(|t| {
            let e = spawn(&mut app.registry, "label", root).unwrap();
            app.registry.get_mut::<UiLabel>(e).unwrap().settings = Some(settings);
            set_text(&mut app.registry, e, t);
            e
        })
        .into();
    app.update();
    assert_eq!(stats(&app).painted_nodes, 2);
    assert_eq!(stats(&app).primitives, 6, "one per glyph");

    app.update();
    assert_eq!(stats(&app).painted_nodes, 0);
    assert_eq!(uploaded(&app), 0);

    set_text(&mut app.registry, labels[0], "aab");
    app.update();
    assert_eq!(stats(&app).painted_nodes, 1);
    assert_eq!(uploaded(&app), 3 * 96, "glyphs already in the atlas");

    set_text(&mut app.registry, labels[0], "aac");
    app.update();
    let bytes = uploaded(&app);
    assert!(
        bytes > 3 * 96 && bytes < 3 * 96 + 4 * 40 * 40,
        "{bytes}: one new glyph"
    );
}

#[test]
fn a_moved_label_keeps_its_primitives_and_a_despawned_one_is_not_drawn() {
    let mut app = app();
    let root = screen_root(&mut app.registry);
    let e = spawn(&mut app.registry, "label", root).unwrap();
    luna_ui::text::set_text(&mut app.registry, e, "moving");
    app.update();
    let drawn = stats(&app).primitives;
    assert!(drawn > 0);

    app.registry.get_mut::<UiPlace>(e).unwrap().offsets[0] = 10.0;
    app.update();
    assert_eq!(
        stats(&app).painted_nodes,
        0,
        "only its transform entry changes"
    );

    app.registry.despawn(e);
    app.update();
    assert_eq!(stats(&app).primitives, 0);
    assert_eq!(stats(&app).painted_nodes, 1, "its primitives are freed");
}

/// A material entity whose fragment function is `body`.
fn material(app: &mut App, body: &str) -> Entity {
    let m = app.registry.spawn((UiMaterial::default(),));
    assert!(set_wgsl(&mut app.registry, m, body));
    m
}

fn material_error(app: &App, m: Entity) -> Option<String> {
    let id = app.registry.blob_id(WGSL_ERROR_BLOB)?;
    let bytes = app.registry.blob(m, id)?;
    Some(String::from_utf8(bytes.to_vec()).unwrap())
}

const RED: &str = "return vec4f(f.color.a, 0.0, 0.0, f.color.a);";

#[test]
fn batches_split_only_around_custom_material_changes() {
    let mut app = app();
    let red = material(&mut app, RED);
    for m in [None, None, Some(red), Some(red), None] {
        let e = node(&mut app, None, &rect([1.0; 4]));
        app.registry.get_mut::<UiCanvas>(e).unwrap().material = m;
    }
    app.update();
    let batches: Vec<(u64, u32)> = ui(&mut app)
        .batches
        .iter()
        .map(|b| (b.material, b.count))
        .collect();
    assert_eq!(batches, [(0, 2), (red.to_bits(), 2), (0, 1)]);
}

#[test]
fn a_roots_draw_list_and_its_batches_are_registry_data() {
    let mut app = app();
    node(&mut app, None, &rect([1.0; 4]));
    node(&mut app, None, &rect([1.0; 4]));
    app.update();
    let root = screen_root(&mut app.registry).unwrap();
    assert_eq!(app.registry.get::<UiDrawList>(root).unwrap().version, 1);
    let blob = app.registry.blob_id(UI_BATCHES_BLOB).unwrap();
    let bytes = app.registry.blob(root, blob).unwrap();
    assert_eq!(bytes.len(), 80, "one batch");
    let count = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    assert_eq!(count, 2, "of both nodes");

    app.update();
    let list = *app.registry.get::<UiDrawList>(root).unwrap();
    assert_eq!(list.version, 1, "an unchanged frame publishes nothing");
}

#[test]
fn a_node_moved_to_another_root_is_drawn_from_that_roots_list() {
    let mut app = app();
    let window = spawn_root(&mut app.registry, ROOT_WINDOW, [64.0; 2]);
    app.registry.get_mut::<UiRoot>(window).unwrap().layer = 1;
    let e = node(&mut app, None, &rect([0.5, 0.0, 0.0, 1.0]));
    node(&mut app, None, &rect([0.1, 0.0, 0.0, 1.0]));
    app.update();
    assert_eq!(reds(&mut app).len(), 2);

    app.registry.attach(e, window, None).unwrap();
    app.update();
    let r: Vec<f32> = reds(&mut app).iter().map(|x| (x * 10.0).round()).collect();
    assert_eq!(r, [1.0], "the screen keeps the other node");
    let moved = UiDrawData::read(&app.registry, window);
    let red = |i: u32| unpack_color(moved.prims[i as usize].c0)[0];
    assert_eq!(
        moved.order.iter().map(|&i| red(i)).collect::<Vec<_>>(),
        [0.5]
    );
    assert_eq!(draws(&app), 2, "one batch per root");

    app.registry.despawn(window);
    app.update();
    assert_eq!(draws(&app), 1);
}

#[test]
fn a_material_that_does_not_compile_gets_its_error_until_it_is_fixed() {
    let mut app = app();
    let m = material(&mut app, "return f.colour;");
    let e = node(&mut app, None, &rect([1.0; 4]));
    app.registry.get_mut::<UiCanvas>(e).unwrap().material = Some(m);
    app.update();
    app.update();
    let error = material_error(&app, m).unwrap();
    assert!(error.contains("colour"), "{error}");
    assert_eq!(draws(&app), 1, "drawn with the default material");

    set_wgsl(&mut app.registry, m, RED);
    app.update();
    app.update();
    assert_eq!(material_error(&app, m).as_deref(), Some(""));
}

/// A screen holding a vbox `width` wide with a label, a centred label, a button and a wrapping
/// label; the vbox.
fn texts(width: f32) -> (App, Entity) {
    use luna_ui::text::*;
    let mut app = app();
    set_screen_size(&mut app.registry, [400.0, 300.0], 1.0);
    let root = screen_root(&mut app.registry);
    let w = &mut app.registry;
    let b = spawn(w, "vbox", root).unwrap();
    set_size(w, b, [width, 280.0], false).unwrap();
    for (kind, text) in [
        ("label", "left words"),
        ("label", "centred words"),
        ("button", "press"),
        ("label", "some words that wrap"),
    ] {
        let e = spawn(w, kind, Some(b)).unwrap();
        set_text(w, e, text);
    }
    let kids = tree::children(w, b);
    w.get_mut::<UiLabel>(kids[1]).unwrap().h_align = ALIGN_H_CENTER;
    w.get_mut::<UiLabel>(kids[3]).unwrap().autowrap = AUTOWRAP_WORD;
    app.update();
    app.update();
    (app, b)
}

/// A screen of `size` filled by an hbox of three columns, each a label, a button, a line edit
/// (its text clipped), a slider and a panel holding a clipping control with a label in it.
fn columns(size: [f32; 2]) -> App {
    let mut app = app();
    set_screen_size(&mut app.registry, size, 1.0);
    let root = screen_root(&mut app.registry);
    let w = &mut app.registry;
    let row = spawn(w, "hbox", root).unwrap();
    set_anchors_and_offsets_preset(w, row, LayoutPreset::FullRect, PresetMode::MinSize, 0).unwrap();
    for i in 0..3 {
        let col = spawn(w, "vbox", Some(row)).unwrap();
        set_size_flags(w, col, 0, SIZE_FILL | SIZE_EXPAND).unwrap();
        for (kind, text) in [
            ("label", "words"),
            ("button", "press"),
            ("line_edit", "typed"),
        ] {
            let e = spawn(w, kind, Some(col)).unwrap();
            text::set_text(w, e, &format!("{text} {i}"));
        }
        spawn(w, "hslider", Some(col)).unwrap();
        let panel = spawn(w, "panel_container", Some(col)).unwrap();
        let clip = spawn(w, "control", Some(panel)).unwrap();
        w.get_mut::<UiCanvas>(clip).unwrap().clip_contents = true;
        w.get_mut::<UiPlace>(clip).unwrap().min_size = [0.0, 16.0];
        let inner = spawn(w, "label", Some(clip)).unwrap();
        text::set_text(w, inner, "a long line that the clip cuts");
        set_size(w, inner, [300.0, 20.0], false).unwrap();
    }
    for _ in 0..3 {
        app.update();
    }
    app
}

/// What the screen draws, back to front: each primitive (without where its glyph sits in the
/// atlas) with its transform entry, then the clip entries and the batches.
fn drawn(app: &mut App) -> (Vec<(luna_renderer::UiPrim, luna_renderer::UiXform)>, Value) {
    let ui = ui(app);
    let prim = |&i: &u32| {
        let p = ui.prims[i as usize];
        let textured = p.texture != luna_renderer::UI_NO_TEXTURE;
        let x = ui.xforms[p.xform as usize];
        let p = luna_renderer::UiPrim {
            xform: 0,
            p0: if textured { [0.0; 4] } else { p.p0 },
            ..p
        };
        (p, x)
    };
    let rest = json!({
        "clips": format!("{:?}", ui.clips),
        "batches": ui.batches.len(),
    });
    (ui.order.iter().map(prim).collect(), rest)
}

#[test]
fn a_resize_that_moves_every_node_draws_what_a_fresh_screen_draws() {
    for (from, to) in [
        ([480.0, 300.0], [400.0, 260.0]),
        ([400.0, 260.0], [520.0, 320.0]),
    ] {
        let mut resized = columns(from);
        set_screen_size(&mut resized.registry, to, 1.0);
        for _ in 0..3 {
            resized.update();
        }
        let mut fresh = columns(to);
        assert_eq!(drawn(&mut resized), drawn(&mut fresh), "{from:?} to {to:?}");
    }
}

#[test]
fn resizing_the_screen_paints_no_label_button_or_line_edit_whose_text_keeps_its_lines() {
    use luna_ui::text::*;
    let mut app = app();
    set_screen_size(&mut app.registry, [400.0, 300.0], 1.0);
    let root = screen_root(&mut app.registry);
    let w = &mut app.registry;
    let b = spawn(w, "vbox", root).unwrap();
    set_anchors_and_offsets_preset(w, b, LayoutPreset::FullRect, PresetMode::MinSize, 0).unwrap();
    for (kind, text) in [
        ("label", "left words"),
        ("label", "centred words"),
        ("button", "press"),
        ("line_edit", "typed"),
    ] {
        let e = spawn(w, kind, Some(b)).unwrap();
        set_text(w, e, text);
    }
    let kids = tree::children(w, b);
    w.get_mut::<UiLabel>(kids[1]).unwrap().h_align = ALIGN_H_CENTER;
    for _ in 0..3 {
        app.update();
    }
    let sizes = |app: &App| -> Vec<[f32; 2]> {
        let rect = |&e: &Entity| app.registry.get::<UiRect>(e).unwrap().size;
        kids.iter().map(rect).collect()
    };
    let before = sizes(&app);
    set_screen_size(&mut app.registry, [360.0, 280.0], 1.0);
    for frame in 0..3 {
        app.update();
        assert_eq!(stats(&app).painted_nodes, 0, "frame {frame}");
    }
    assert!(sizes(&app).iter().zip(&before).all(|(a, b)| a[0] < b[0]));
}

#[test]
fn a_new_screen_scale_paints_every_text_again() {
    let (mut app, _) = texts(220.0);
    set_screen_size(&mut app.registry, [400.0, 300.0], 2.0);
    app.update();
    assert!(stats(&app).painted_nodes >= 4, "the labels and the button");
}

/// The drawn primitives back to front, without their transform entries and where their glyphs
/// sit in the atlas.
fn drawn_prims(app: &mut App) -> Vec<luna_renderer::UiPrim> {
    let ui = ui(app);
    let prim = |&i: &u32| {
        let p = ui.prims[i as usize];
        let textured = p.texture != luna_renderer::UI_NO_TEXTURE;
        luna_renderer::UiPrim {
            xform: 0,
            p0: if textured { [0.0; 4] } else { p.p0 },
            ..p
        }
    };
    ui.order.iter().map(prim).collect()
}

#[test]
fn a_resize_paints_only_the_text_that_wraps_and_draws_what_a_fresh_paint_draws() {
    let (mut resized, b) = texts(220.0);
    set_size(&mut resized.registry, b, [151.0, 280.0], false).unwrap();
    resized.update();
    assert_eq!(stats(&resized).painted_nodes, 1, "the wrapping label");

    let (mut fresh, _) = texts(151.0);
    assert_eq!(drawn_prims(&mut resized), drawn_prims(&mut fresh));
}
