//! The demo's UI panel on the null backend, driven the way an agent drives it: found through the
//! `demo.ui` singleton and changed with `script.eval`, clicked with `ui.input.click`, typed into
//! with `platform.input.simulate`, its `UiEvent` records read with `script.eval`.

use luna::luna_renderer::{Backend, PrimKind, RendererConfig, Target, UiDrawData};
use luna::luna_scene::Asset;
use luna::luna_ui::text::{self, UiFont};
use luna::luna_ui::{self, screen_root, set_screen_size};
use luna::{App, Entity};
use serde_json::{Value, json};

fn demo() -> App {
    let mut app = fps_and_replay::app(RendererConfig {
        target: Target::Offscreen {
            width: 1280,
            height: 720,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    let host = app
        .registry
        .find_singleton(luna::luna_script::MODULE)
        .unwrap();
    let settings = app
        .registry
        .get_mut::<luna::luna_script::ScriptSettings>(host);
    settings.unwrap().eval = 1;
    set_screen_size(&mut app.registry, [1280.0, 720.0], 1.0);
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

/// What `code` returns through `script.eval`.
fn eval(app: &mut App, code: &str) -> Value {
    let got = app.invoke("script.eval", json!({ "code": code }));
    got.unwrap_or_else(|e| panic!("{e}\n{code}"))["value"].clone()
}

/// The panel's widgets by name, as an agent reads them.
fn widgets(app: &mut App) -> serde_json::Map<String, Value> {
    let code = r#"
        import { DemoUi } from "demo.ui";
        return luna.registry.get(luna.registry.singleton("demo.ui"), DemoUi);
    "#;
    eval(app, code).as_object().unwrap().clone()
}

fn widget(app: &mut App, name: &str) -> Entity {
    let bits = widgets(app)[name].as_u64().unwrap();
    Entity::from_bits(bits).unwrap()
}

/// The causes of the `kind` events `source` emitted.
fn events(app: &mut App, kind: &str, source: Entity) -> Vec<Value> {
    let code = format!(
        r#"
        import {{ UiEvent }} from "luna.ui";
        const events = luna.registry.events(UiEvent, 0);
        const causes = [];
        for (let i = 0; i < events.len; i++) {{
          if (luna.registry.symbolName(events.kind(i)) === "{kind}" && events.source(i) === {source}) {{
            causes.push(events.cause(i));
          }}
        }}
        return causes;
        "#,
        source = source.to_bits()
    );
    eval(app, &code).as_array().unwrap().clone()
}

/// Sets `UiCanvas.visible` of `node`.
fn show(app: &mut App, node: Entity, visible: bool) {
    let code = format!(
        r#"
        import {{ UiCanvas }} from "luna.ui";
        luna.registry.set({node}, UiCanvas, {{ visible: {visible} }});
        "#,
        node = node.to_bits()
    );
    eval(app, &code);
}

#[test]
fn the_panel_names_its_widgets_on_the_demo_ui_singleton() {
    let mut app = demo();
    for (name, bits) in widgets(&mut app) {
        let e = Entity::from_bits(bits.as_u64().unwrap()).unwrap();
        assert!(app.registry.contains(e), "{name}");
        let kind = app.registry.get::<luna_ui::UiKind>(e);
        assert!(kind.is_some(), "{name} is a UI node");
    }
    let code = r#"
        import { UiNode } from "luna.ui";
        return luna.registry.query(UiNode).length;
    "#;
    let nodes = eval(&mut app, code).as_u64().unwrap();
    assert!(nodes > 50, "{nodes}");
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
    assert_eq!(pressed, [json!(luna_ui::events::CAUSE_AGENT)]);
}

#[test]
fn hiding_the_panel_over_mcp_takes_its_drawing_off_the_screen() {
    let mut app = demo();
    let drawn = |app: &mut App| {
        let root = screen_root(&mut app.registry).unwrap();
        UiDrawData::read(&app.registry, root).order.len()
    };
    let shown = drawn(&mut app);
    let panel = widget(&mut app, "panel");
    show(&mut app, panel, false);
    frame(&mut app);
    assert_eq!(drawn(&mut app), 0, "the panel drew {shown} primitives");
    show(&mut app, panel, true);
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
    assert_eq!(text::text(&mut app.registry, field), "hi");
}

#[test]
fn the_rich_text_shows_the_imported_picture_in_the_imported_font() {
    let mut app = demo();
    let mut fonts = 0;
    app.registry
        .query::<(&Asset, &UiFont)>()
        .for_each(&mut app.registry, |(a, _)| {
            assert_eq!(a.state, Asset::READY);
            fonts += 1;
        });
    assert_eq!(fonts, 2, "the imported font and the Chinese face");
    let root = screen_root(&mut app.registry).unwrap();
    let d = UiDrawData::read(&app.registry, root);
    let images = d
        .order
        .iter()
        .filter(|&&i| d.prims[i as usize].kind_flags & 0xff == PrimKind::Image as u32)
        .count();
    assert!(images >= 1, "the checker picture is drawn");
    let rich = widget(&mut app, "rich_text");
    let parsed = luna_ui::rich_text_parsed_text(&mut app.registry, rich).unwrap();
    assert!(parsed.contains("luna"), "{parsed}");
}

#[test]
fn the_rich_text_keeps_its_imported_font_across_the_idle_time() {
    let mut app = demo();
    // Only the rich text's `[font=…]` path names the font.
    let font = luna::luna_scene::find_path(&app.registry, fps_and_replay::FONT).unwrap();
    let rich = widget(&mut app, "rich_text");
    let shown = |app: &App| {
        app.registry
            .get::<luna_ui::UiRichTextState>(rich)
            .unwrap()
            .content
    };
    let before = shown(&app);
    for _ in 0..2 {
        luna::luna_resource::advance_clock(&app.registry, 11_000);
        frame(&mut app);
    }
    frame(&mut app);
    assert_eq!(app.registry.get::<Asset>(font).unwrap().state, Asset::READY);
    let data = app.registry.blob_id(text::FONT_DATA_BLOB).unwrap();
    assert!(
        app.registry.blob(font, data).is_some(),
        "the font's file stays"
    );
    assert_eq!(shown(&app), before, "laid out in the same font");
}

#[test]
fn the_video_player_plays_the_imported_clip() {
    let mut app = demo();
    let video = widget(&mut app, "video");
    let player = *app
        .registry
        .get::<luna::luna_video::UiVideo>(video)
        .unwrap();
    let clip = luna::luna_scene::find_path(&app.registry, fps_and_replay::CLIP);
    assert_eq!(player.stream, clip, "the clip's asset");
    let info = app
        .registry
        .get::<luna::luna_video::VideoStream>(clip.unwrap());
    assert_eq!(info.map(|i| (i.width, i.height)), Some((120, 68)));
    assert!(player.texture.is_some(), "a frame is shown");
}

#[test]
fn the_demo_shows_composed_widgets_and_handles_input_on_the_custom_level() {
    let mut app = demo();
    let showcase = widget(&mut app, "compositions");
    let names: Vec<String> = app
        .registry
        .descendants(showcase)
        .filter_map(|node| {
            let kind = app.registry.get::<luna_ui::UiKind>(node)?.kind;
            app.registry
                .symbol_name(luna::luna_ecs::Symbol(kind))
                .map(str::to_owned)
        })
        .collect();
    for kind in [
        "luna.ui_kit.spin_box",
        "luna.ui_kit.menu_button",
        "luna.ui_kit.option_button",
        "luna.ui_kit.tab_container",
        "luna.ui_kit.tab_bar",
        "luna.ui_kit.foldable",
        "luna.ui_kit.split",
        "luna.ui_kit.accept_dialog",
        "luna.ui_kit.confirmation_dialog",
        "demo.ui.level",
    ] {
        assert!(names.iter().any(|name| name == kind), "missing {kind}");
    }

    let level = widget(&mut app, "level");
    let scroll = app
        .registry
        .ancestors(level)
        .find(|&parent| app.registry.get::<luna_ui::UiScroll>(parent).is_some())
        .unwrap();
    luna_ui::ensure_control_visible(&mut app.registry, scroll, level).unwrap();
    frame(&mut app);
    app.invoke("ui.input.click", json!({ "entity": level.to_bits() }))
        .unwrap();
    frame(&mut app);
    assert_eq!(
        events(&mut app, "demo.ui.level.changed", level),
        [json!(luna_ui::events::CAUSE_AGENT)]
    );
}
