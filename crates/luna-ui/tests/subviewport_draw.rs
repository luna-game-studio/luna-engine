//! A sub-viewport host on the null backend: it draws the texture of the root it shows, which
//! the renderer draws first and samples in the screen's pass.

use luna_app::App;
use luna_renderer::{
    Backend, RendererConfig, RendererModule, Target, UiDrawData, UiDrawTarget, UiDrawTexture,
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

/// The live passes of the last frame, in order.
fn passes(app: &mut App) -> Vec<Value> {
    let frame = app.invoke("render.frame.describe", json!({})).unwrap();
    let passes = frame["passes"].as_array().unwrap().clone();
    passes
        .into_iter()
        .filter(|p| p["culled"] == false)
        .collect()
}

/// The render targets the UI draws as textures: id, size and the `GpuTexture`.
fn shown(app: &mut App) -> Vec<(u32, u32, u32, Option<luna_ecs::Entity>)> {
    let mut out = vec![];
    let mut q = app.registry.query::<(&UiDrawTexture, &UiDrawTarget)>();
    q.for_each(&mut app.registry, |(t, s)| {
        out.push((t.id, t.width, t.height, s.texture))
    });
    out
}

#[test]
fn a_host_draws_its_roots_texture_which_is_drawn_before_the_screen_samples_it() {
    let mut app = app();
    let screen = screen_root(&mut app.registry).unwrap();
    let (root, texture) = spawn_offscreen_root(&mut app.registry, [32, 16], 1.0);
    let host = spawn(&mut app.registry, "sub_viewport_container", Some(screen)).unwrap();
    app.registry
        .get_mut::<UiSubViewportHost>(host)
        .unwrap()
        .root = Some(root);
    let inside = spawn(&mut app.registry, "control", Some(root)).unwrap();
    let mut l = DrawList::new();
    l.rect(
        [0.0, 0.0, 4.0, 4.0],
        [1.0, 0.0, 0.0, 1.0],
        true,
        -1.0,
        false,
    );
    set_draw(&mut app.registry, inside, &l);
    app.update();

    let ui = UiDrawData::read(&app.registry, screen);
    assert_eq!(ui.prims.len(), 1, "the host's image");
    let id = ui.batches[0].textures[0];
    assert_eq!(shown(&mut app), [(id, 32, 16, Some(texture))]);

    let passes = passes(&mut app);
    let names: Vec<&str> = passes.iter().map(|p| p["name"].as_str().unwrap()).collect();
    let offscreen = format!("ui.{}", root.to_bits());
    let first = names.iter().position(|&n| n == offscreen).unwrap();
    let ui = names.iter().position(|&n| n == "ui").unwrap();
    assert!(first < ui, "{names:?}");
    let reads = passes[ui]["uses"].as_array().unwrap().iter().any(|u| {
        u["resource"] == "gpu_texture" && u["state"].as_str().unwrap().starts_with("ShaderRead")
    });
    assert!(reads, "{:#?}", passes[ui]);

    // A stretched host draws over its whole rect and resizes the root and its texture.
    let h = app.registry.get_mut::<UiSubViewportHost>(host).unwrap();
    (h.stretch, h.shrink) = (true, 2);
    set_size(&mut app.registry, host, [40.0, 20.0], false).unwrap();
    app.update();
    assert_eq!(app.registry.get::<UiRoot>(root).unwrap().size, [20.0, 10.0]);
    let s = shown(&mut app);
    assert_eq!((s.len(), s[0].1, s[0].2), (1, 20, 10));
}
