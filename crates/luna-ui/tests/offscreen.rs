//! Offscreen roots, `clip_children` layers and linear roots on the null backend: what `luna.ui`
//! publishes on its roots and which passes the renderer records for them.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{
    Backend, GpuTexture, RendererConfig, RendererModule, Target, UI_LAYER_TEXTURE, UI_LIST_LINEAR,
    UI_NO_TEXTURE, UiDrawData, UiDrawList, unpack_color,
};
use luna_ui::draw::*;
use luna_ui::*;
use serde_json::json;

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

fn node(app: &mut App, parent: Entity, color: [f32; 4]) -> Entity {
    let e = spawn(&mut app.registry, "control", Some(parent)).unwrap();
    let mut l = DrawList::new();
    l.rect([0.0, 0.0, 4.0, 4.0], color, true, -1.0, false);
    set_draw(&mut app.registry, e, &l);
    e
}

/// The live passes of the last frame, in order.
fn passes(app: &mut App) -> Vec<String> {
    let frame = app.invoke("render.frame.describe", json!({})).unwrap();
    frame["passes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["culled"] == false)
        .map(|p| p["name"].as_str().unwrap().to_owned())
        .collect()
}

fn position(passes: &[String], name: &str) -> usize {
    passes
        .iter()
        .position(|p| p == name)
        .unwrap_or_else(|| panic!("no pass `{name}` in {passes:?}"))
}

#[test]
fn an_offscreen_root_draws_into_its_texture_before_the_scene() {
    let mut app = app();
    let (root, texture) = spawn_offscreen_root(&mut app.registry, [32, 16], 1.0);
    assert_eq!(
        app.registry.get::<GpuTexture>(texture).copied(),
        Some(GpuTexture {
            width: 32,
            height: 16,
            format: GpuTexture::RGBA8,
            usage: GpuTexture::SAMPLED | GpuTexture::RENDER_TARGET,
        })
    );
    assert_eq!(app.registry.get::<UiRoot>(root).unwrap().size, [32.0, 16.0]);
    node(&mut app, root, [1.0, 0.0, 0.0, 1.0]);
    app.update();
    let list = *app.registry.get::<UiDrawList>(root).expect("published");
    assert_eq!(list.target, Some(texture));
    assert_eq!(
        list.clear,
        [0.3, 0.3, 0.3, 1.0],
        "Godot's default clear colour"
    );
    assert_eq!(UiDrawData::read(&app.registry, root).order.len(), 1);
    let passes = passes(&mut app);
    let ui = position(&passes, &format!("ui.{}", root.to_bits()));
    assert!(ui < position(&passes, "material_resolve"), "{passes:?}");

    app.registry.get_mut::<UiRoot>(root).unwrap().flags |= ROOT_TRANSPARENT | ROOT_LINEAR_HDR;
    app.update();
    let list = *app.registry.get::<UiDrawList>(root).unwrap();
    assert_eq!(list.clear, [0.0; 4]);
    assert_eq!(list.flags & UI_LIST_LINEAR, UI_LIST_LINEAR);
}

/// Per batch of `root`'s list: the layer it draws into, the layer it shows (0: none) and the red
/// channel of its primitives' fill.
fn batches(app: &App, root: Entity) -> Vec<(u32, u32, Vec<f32>)> {
    let ui = UiDrawData::read(&app.registry, root);
    ui.batches
        .iter()
        .map(|b| {
            let shows = b
                .textures
                .iter()
                .find(|&&t| t & UI_LAYER_TEXTURE != 0 && t != UI_NO_TEXTURE)
                .map_or(0, |t| t & !UI_LAYER_TEXTURE);
            let order = &ui.order[b.first as usize..(b.first + b.count) as usize];
            let reds = order
                .iter()
                .map(|&i| unpack_color(ui.prims[i as usize].c0)[0])
                .collect();
            (b.layer, shows, reds)
        })
        .collect()
}

#[test]
fn clip_children_draws_the_children_into_a_layer_shown_through_the_parent() {
    for (mode, layer) in [
        (CLIP_CHILDREN_ONLY, vec![0.25]),
        (CLIP_CHILDREN_AND_DRAW, vec![0.125, 0.25]),
    ] {
        let mut app = app();
        let root = screen_root(&mut app.registry).unwrap();
        let parent = node(&mut app, root, [0.125, 0.0, 0.0, 1.0]);
        node(&mut app, parent, [0.25, 0.0, 0.0, 1.0]);
        node(&mut app, root, [0.375, 0.0, 0.0, 1.0]);
        app.registry
            .get_mut::<UiCanvas>(parent)
            .unwrap()
            .clip_children = mode;
        app.update();
        assert_eq!(
            batches(&app, root),
            [(1, 0, layer), (0, 1, vec![0.125]), (0, 0, vec![0.375])],
            "mode {mode}"
        );
        let passes = passes(&mut app);
        let copy = position(&passes, "ui.layer_copy");
        assert!(copy < position(&passes, "ui.layer"), "{passes:?}");
        assert!(position(&passes, "ui.layer") < position(&passes, "ui"));
    }
}

#[test]
fn a_child_with_another_z_index_escapes_the_layer_and_a_parent_drawing_nothing_clips_nothing() {
    let mut app = app();
    let root = screen_root(&mut app.registry).unwrap();
    let parent = node(&mut app, root, [0.125, 0.0, 0.0, 1.0]);
    node(&mut app, parent, [0.25, 0.0, 0.0, 1.0]);
    let above = node(&mut app, parent, [0.375, 0.0, 0.0, 1.0]);
    app.registry
        .get_mut::<UiCanvas>(parent)
        .unwrap()
        .clip_children = CLIP_CHILDREN_ONLY;
    app.registry.get_mut::<UiCanvas>(above).unwrap().z_index = 1;
    app.update();
    assert_eq!(
        batches(&app, root),
        [(1, 0, vec![0.25]), (0, 1, vec![0.125]), (0, 0, vec![0.375])]
    );

    // Godot makes no canvas group for an item without drawing.
    let empty = spawn(&mut app.registry, "control", Some(root)).unwrap();
    node(&mut app, empty, [0.5, 0.0, 0.0, 1.0]);
    app.registry
        .get_mut::<UiCanvas>(empty)
        .unwrap()
        .clip_children = CLIP_CHILDREN_ONLY;
    app.update();
    assert_eq!(
        batches(&app, root),
        [
            (1, 0, vec![0.25]),
            (0, 1, vec![0.125]),
            (0, 0, vec![0.5, 0.375])
        ]
    );
}
