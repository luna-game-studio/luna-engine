//! Offscreen roots, `clip_children` layers and linear roots on the null backend: what `luna.ui`
//! publishes on its roots and which passes the renderer records for them.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{
    Backend, GpuTexture, RendererConfig, RendererModule, Target, UI_LIST_LINEAR, UiDrawData,
    UiDrawList,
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
    set_screen_size(&mut app.world, [64.0; 2], 1.0);
    app
}

fn node(app: &mut App, parent: Entity, color: [f32; 4]) -> Entity {
    let e = spawn(&mut app.world, "control", Some(parent)).unwrap();
    let mut l = DrawList::new();
    l.rect([0.0, 0.0, 4.0, 4.0], color, true, -1.0, false);
    set_draw(&mut app.world, e, &l);
    e
}

/// The live passes of the last frame, in order.
fn passes(app: &mut App) -> Vec<String> {
    let frame = app.invoke("render.describe_frame", json!({})).unwrap();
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
    let (root, texture) = spawn_offscreen_root(&mut app.world, [32, 16], 1.0);
    assert_eq!(
        app.world.get::<GpuTexture>(texture).copied(),
        Some(GpuTexture {
            width: 32,
            height: 16,
            format: GpuTexture::RGBA8,
            usage: GpuTexture::SAMPLED | GpuTexture::RENDER_TARGET,
        })
    );
    assert_eq!(app.world.get::<UiRoot>(root).unwrap().size, [32.0, 16.0]);
    node(&mut app, root, [1.0, 0.0, 0.0, 1.0]);
    app.update();
    let list = *app.world.get::<UiDrawList>(root).expect("published");
    assert_eq!(list.target, Some(texture));
    assert_eq!(list.clear, [0.3, 0.3, 0.3, 1.0], "Godot's default clear colour");
    assert_eq!(UiDrawData::read(&app.world, root).order.len(), 1);
    let passes = passes(&mut app);
    let ui = position(&passes, &format!("ui.{}", root.to_bits()));
    assert!(ui < position(&passes, "material_resolve"), "{passes:?}");

    app.world.get_mut::<UiRoot>(root).unwrap().flags |= ROOT_TRANSPARENT | ROOT_LINEAR_HDR;
    app.update();
    let list = *app.world.get::<UiDrawList>(root).unwrap();
    assert_eq!(list.clear, [0.0; 4]);
    assert_eq!(list.flags & UI_LIST_LINEAR, UI_LIST_LINEAR);
}
