//! The demo's UI panel on the null backend, driven the way an agent drives it: found through the
//! `demo.ui` singleton, clicked with `ui.input.click`, typed into with `platform.input.simulate`,
//! its events read with `ui.event.read`.

use luna::luna_renderer::{Backend, PrimKind, RendererConfig, Target, UiDrawData};
use luna::luna_scene::Asset;
use luna::luna_ui::text::{self, UiFont};
use luna::luna_ui::{self, screen_root, set_screen_size};
use luna::{App, Entity};
use serde_json::{Value, json};

fn demo() -> App {
    let mut app = luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 1280,
            height: 720,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    set_screen_size(&mut app.world, [1280.0, 720.0], 1.0);
    for _ in 0..3 {
        frame(&mut app);
    }
    app
}

/// Runs one frame without device input, as the platform loop does.
fn frame(app: &mut App) {
    let time = luna::Time::new(luna::luna_platform::Instant::now());
    luna::step(
        app,
        luna::PlatformFrame {
            events: vec![],
            time,
        },
    );
}

/// The panel's widgets by name, as an agent reads them.
fn widgets(app: &mut App) -> serde_json::Map<String, Value> {
    let ui = app
        .invoke("ecs.singleton.get", json!({ "name": "demo.ui" }))
        .unwrap();
    ui["components"]["luna-demo::DemoUi"]
        .as_object()
        .unwrap()
        .clone()
}

fn widget(app: &mut App, name: &str) -> Entity {
    let bits = widgets(app)[name].as_u64().unwrap();
    Entity::from_bits(bits).unwrap()
}

fn events(app: &mut App, kind: &str, source: Entity) -> Vec<Value> {
    let args = json!({ "kinds": [kind], "source": source.to_bits() });
    let read = app.invoke("ui.event.read", args).unwrap();
    read["events"].as_array().unwrap().clone()
}

#[test]
fn the_panel_names_its_widgets_on_the_demo_ui_singleton() {
    let mut app = demo();
    let kinds = |app: &mut App, e: Entity| {
        let node = app
            .invoke("ui.get", json!({ "entity": e.to_bits() }))
            .unwrap();
        node["components"]["UiKind"].clone()
    };
    for (name, bits) in widgets(&mut app) {
        let e = Entity::from_bits(bits.as_u64().unwrap()).unwrap();
        assert!(app.world.contains(e), "{name}");
        assert!(!kinds(&mut app, e).is_null(), "{name} is a UI node");
    }
    let tree = app.invoke("ui.tree.get", json!({ "limit": 0 })).unwrap();
    assert!(tree["total"].as_u64().unwrap() > 50, "{tree}");
}

#[test]
fn clicking_the_button_over_mcp_presses_it() {
    let mut app = demo();
    let button = widget(&mut app, "button");
    app.invoke("ui.input.click", json!({ "entity": button.to_bits() }))
        .unwrap();
    for _ in 0..2 {
        frame(&mut app);
    }
    let pressed = events(&mut app, "pressed", button);
    assert_eq!(pressed.len(), 1, "{pressed:?}");
    assert_eq!(pressed[0]["cause"], "agent");
}

#[test]
fn hiding_the_panel_over_mcp_takes_its_drawing_off_the_screen() {
    let mut app = demo();
    let drawn = |app: &mut App| {
        let root = screen_root(&mut app.world).unwrap();
        UiDrawData::read(&app.world, root).order.len()
    };
    let shown = drawn(&mut app);
    let panel = widget(&mut app, "panel");
    let hide =
        json!({ "entity": panel.to_bits(), "components": { "UiCanvas": { "visible": false } } });
    app.invoke("ui.set", hide).unwrap();
    frame(&mut app);
    assert_eq!(drawn(&mut app), 0, "the panel drew {shown} primitives");
    let show =
        json!({ "entity": panel.to_bits(), "components": { "UiCanvas": { "visible": true } } });
    app.invoke("ui.set", show).unwrap();
    frame(&mut app);
    assert_eq!(drawn(&mut app), shown);
}

#[test]
fn text_typed_after_a_click_lands_in_the_line_edit() {
    let mut app = demo();
    let field = widget(&mut app, "line_edit");
    app.invoke("ui.input.click", json!({ "entity": field.to_bits() }))
        .unwrap();
    frame(&mut app);
    let typed = json!({ "events": [{ "type": "text", "text": "hi" }] });
    app.invoke("platform.input.simulate", typed).unwrap();
    frame(&mut app);
    assert_eq!(text::text(&mut app.world, field), "hi");
}

#[test]
fn the_rich_text_shows_the_imported_picture_in_the_imported_font() {
    let mut app = demo();
    let mut fonts = 0;
    app.world
        .query::<(&Asset, &UiFont)>()
        .for_each(&mut app.world, |(a, _)| {
            assert_eq!(a.state, Asset::READY);
            fonts += 1;
        });
    assert_eq!(fonts, 1, "the imported font");
    let root = screen_root(&mut app.world).unwrap();
    let d = UiDrawData::read(&app.world, root);
    let images = d
        .order
        .iter()
        .filter(|&&i| d.prims[i as usize].kind_flags & 0xff == PrimKind::Image as u32)
        .count();
    assert!(images >= 1, "the checker picture is drawn");
    let rich = widget(&mut app, "rich_text");
    let parsed = luna_ui::rich_text_parsed_text(&mut app.world, rich).unwrap();
    assert!(parsed.contains("luna"), "{parsed}");
}
