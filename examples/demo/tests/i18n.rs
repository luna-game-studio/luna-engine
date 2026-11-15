//! The demo in English and Chinese: its string tables, the panel bound to them, the language
//! menu, the window title, the starting language, `en-XA`, and the web pack's languages and
//! cut Chinese font.

use std::path::Path;

use luna::luna_ecs::Symbol;
use luna::luna_i18n::args;
use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::luna_scene::Pack;
use luna::luna_ui::text;
use luna::luna_ui::widgets::menu_button::option_items;
use luna::luna_ui::{GLOBAL_VISIBLE_IN_TREE, UiGlobal, UiNode, UiRect, set_screen_size};
use luna::{App, Entity};
use luna_demo::DemoUi;
use serde_json::{Map, Value, json};

/// The demo's string tables.
const STRINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/strings");

#[test]
fn the_demo_tables_pass_check_strings() {
    let report = luna::luna_i18n::testing::check_strings(STRINGS, "")
        .unwrap_or_else(|problems| panic!("{}", problems.join("\n")));
    let zh: Vec<_> = report
        .languages
        .iter()
        .filter(|l| l.language == "zh-CN")
        .collect();
    assert_eq!(zh.len(), 1, "a Chinese table: {report:?}");
    assert!(
        zh[0].missing.is_empty() && zh[0].stale.is_empty(),
        "every message is translated and fresh: {zh:?}"
    );
    let english = std::fs::read_to_string(format!("{STRINGS}/en.strings.toml")).unwrap();
    let undescribed: Vec<String> = messages(&english)
        .into_iter()
        .filter(|(_, m)| m.get("description").and_then(|d| d.as_str()).is_none())
        .map(|(id, _)| id)
        .collect();
    assert!(
        undescribed.is_empty(),
        "described in English: {undescribed:?}"
    );
}

/// Each message of a table's TOML, by id: the tables holding `text` or plural forms.
fn messages(toml: &str) -> Vec<(String, serde_json::Map<String, serde_json::Value>)> {
    let value = luna_data::toml::parse(toml).unwrap();
    let json: serde_json::Value = serde_json::from_str(&luna_data::json::write(&value)).unwrap();
    let mut out = Vec::new();
    let mut todo = vec![(String::new(), json)];
    while let Some((id, value)) = todo.pop() {
        let serde_json::Value::Object(fields) = value else {
            continue;
        };
        let form = |k: &str| ["text", "zero", "one", "two", "few", "many", "other"].contains(&k);
        if fields.iter().any(|(k, v)| form(k) && v.is_string()) {
            out.push((id.clone(), fields.clone()));
        }
        for (k, v) in fields {
            let id = if id.is_empty() {
                k
            } else {
                format!("{id}.{k}")
            };
            todo.push((id, v));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn null_renderer() -> RendererConfig {
    RendererConfig {
        target: Target::Offscreen {
            width: 1280,
            height: 720,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    }
}

/// The demo on the null renderer, its player's languages `system`, before its first frame.
fn unstepped(system: &[&str]) -> App {
    luna::luna_i18n::testing::set_system_languages(system);
    let mut app = luna_demo::app(null_renderer());
    set_screen_size(&mut app.registry, [1280.0, 720.0], 1.0);
    app
}

/// The demo on the null renderer, its player's languages `system`, after three frames.
fn demo(system: &[&str]) -> App {
    let mut app = unstepped(system);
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

/// Asks for `tag` and runs the frames that switch to it and lay it out.
fn switch(app: &mut App, tag: &str) {
    luna::luna_i18n::set_language(&mut app.registry, tag).unwrap();
    for _ in 0..2 {
        frame(app);
    }
}

/// The UI nodes.
fn nodes(app: &mut App) -> Vec<Entity> {
    let mut out = Vec::new();
    let w = &mut app.registry;
    w.query::<(Entity, &UiNode)>()
        .for_each(w, |(e, _)| out.push(e));
    out
}

/// What every UI node shows.
fn shown(app: &mut App) -> Vec<String> {
    let nodes = nodes(app);
    nodes
        .into_iter()
        .map(|e| text::shown(&app.registry, e))
        .filter(|s| !s.is_empty())
        .collect()
}

#[test]
fn the_demo_starts_in_the_first_system_language_it_has() {
    let mut app = demo(&["fr-FR", "zh-CN"]);
    assert_eq!(luna::luna_i18n::language(&app.registry), "zh-CN");
    let said = shown(&mut app);
    assert!(said.iter().any(|s| s == "luna 界面"), "{said:?}");
    drop(app);

    let mut app = demo(&["fr-FR", "de-DE"]);
    assert_eq!(luna::luna_i18n::language(&app.registry), "en");
    let said = shown(&mut app);
    assert!(said.iter().any(|s| s == "luna UI"), "{said:?}");
}

/// The `demo.ui` singleton's widgets.
fn widgets(app: &App) -> DemoUi {
    let s = app.registry.find_singleton(luna_demo::DEMO_UI).unwrap();
    *app.registry.get::<DemoUi>(s).unwrap()
}

/// What the flow's buttons say, in order.
fn flow_words(app: &mut App) -> Vec<String> {
    let flow = widgets(app).flow.unwrap();
    let buttons = luna::luna_ui::tree::children(&app.registry, flow);
    buttons
        .into_iter()
        .map(|b| text::shown(&app.registry, b))
        .collect()
}

/// Clicks `e` as an agent does, then runs the frames that take the click.
fn click(app: &mut App, e: Entity) {
    app.invoke("ui.input.click", json!({ "entity": e.to_bits() }))
        .unwrap();
    for _ in 0..2 {
        frame(app);
    }
}

#[test]
fn the_language_menu_switches_the_panel_and_rebuilds_the_flow_buttons() {
    let mut app = demo(&["en-US"]);
    let english = ["Flow", "wraps", "its", "children", "onto", "more", "lines"];
    assert_eq!(flow_words(&mut app), english);
    let menu = widgets(&app).language.unwrap();
    assert_eq!(text::shown(&app.registry, menu), "English");
    let items = option_items(&app.registry, menu);
    let names: Vec<String> = items
        .iter()
        .map(|&i| text::shown(&app.registry, i))
        .collect();
    assert_eq!(names, ["English", "简体中文"]);

    click(&mut app, menu);
    click(&mut app, items[1]);
    frame(&mut app);
    assert_eq!(luna::luna_i18n::language(&app.registry), "zh-CN");
    let chinese = ["流式布局", "会把", "子控件", "排到", "更多的", "行", "上"];
    assert_eq!(flow_words(&mut app), chinese);
    assert_eq!(text::shown(&app.registry, menu), "简体中文");
    assert!(shown(&mut app).iter().any(|s| s == "luna 界面"));

    // A switch from elsewhere (an agent, a script) rebuilds them too, and the menu follows.
    switch(&mut app, "en");
    assert_eq!(flow_words(&mut app), english);
    assert_eq!(text::shown(&app.registry, menu), "English");
}

/// The main window's title, as `platform.get` reads it.
fn title(app: &mut App) -> String {
    let info = app.invoke("platform.get", json!({})).unwrap();
    info["title"].as_str().unwrap().to_string()
}

#[test]
fn the_window_title_follows_the_language() {
    let mut app = demo(&["en-US"]);
    assert_eq!(title(&mut app), "luna demo");
    switch(&mut app, "zh-CN");
    assert_eq!(title(&mut app), "luna 演示");
    switch(&mut app, "en-XA");
    assert_eq!(title(&mut app), "«ļüñà ďémö~~~~»");
}

/// Messages whose Chinese is their English: each language's name in its own words.
const SAME_IN_CHINESE: [&str; 2] = ["demo.language.en", "demo.language.zh-CN"];

/// Everything `e` shows: its text, and a tree's or tree item's columns.
fn texts_of(app: &App, e: Entity) -> Vec<String> {
    let w = &app.registry;
    let mut out = vec![text::shown(w, e)];
    out.extend(luna::luna_ui::item_texts(w, e));
    out.extend(luna::luna_ui::column_titles(w, e));
    out.retain(|s| !s.is_empty());
    out
}

/// The nodes bound to a `demo.` message other than `SAME_IN_CHINESE`, by their shown text, a
/// tree's and tree items' columns, or a tab container page's title.
fn bound_to_demo(app: &mut App) -> Vec<Entity> {
    let keys = app.registry.register_blob(text::TEXT_KEYS_BLOB);
    let nodes = nodes(app);
    let w = &app.registry;
    let demo = |id: &str| id.starts_with("demo.") && !SAME_IN_CHINESE.contains(&id);
    nodes
        .into_iter()
        .filter(|&e| {
            let key = w.get::<text::UiText>(e).map_or(0, |t| t.key);
            let named = w.symbol_name(Symbol(key)).is_some_and(demo);
            let columns = w.blob(e, keys).unwrap_or_default();
            named || String::from_utf8_lossy(columns).split('\0').any(demo)
        })
        .collect()
}

#[test]
fn in_chinese_no_bound_text_of_the_panel_shows_its_english() {
    let read = |name: &str| std::fs::read_to_string(format!("{STRINGS}/{name}")).unwrap();
    let chinese = messages(&read("zh-CN.strings.toml"));
    let same: Vec<String> = messages(&read("en.strings.toml"))
        .into_iter()
        .filter(|(id, m)| {
            let forms = ["text", "other"];
            let same = |c: &Map<String, Value>| forms.iter().all(|f| c.get(*f) == m.get(*f));
            chinese.iter().any(|(z, c)| z == id && same(c))
        })
        .map(|(id, _)| id)
        .collect();
    assert_eq!(
        same, SAME_IN_CHINESE,
        "messages whose Chinese is their English"
    );

    let mut app = demo(&["en-US"]);
    let bound = bound_to_demo(&mut app);
    assert!(bound.len() > 90, "{} bound nodes", bound.len());
    let english: Vec<Vec<String>> = bound.iter().map(|&e| texts_of(&app, e)).collect();
    let english_flow = flow_words(&mut app);
    switch(&mut app, "zh-CN");
    for (&e, english) in bound.iter().zip(&english) {
        let shown = texts_of(&app, e);
        let kept: Vec<&String> = shown.iter().filter(|s| english.contains(s)).collect();
        assert!(
            kept.is_empty(),
            "{kept:?} still shown in Chinese, among {shown:?}"
        );
    }
    let flow = flow_words(&mut app);
    assert!(
        !flow.iter().any(|w| english_flow.contains(w)),
        "the flow's words: {flow:?}"
    );
}

#[test]
fn the_panel_in_en_xa_shows_no_unbound_text() {
    let mut app = demo(&["en-US"]);
    switch(&mut app, "en-XA");
    // The flow's buttons are its message's words, so only the first starts with `«`.
    let flow = luna::luna_i18n::text(&app.registry, "demo.containers.flow", args! {});
    assert_eq!(flow_words(&mut app).join(" "), flow);
    let ui = widgets(&app);
    let nodes = nodes(&mut app);
    let w = &app.registry;
    let under = |e: Entity, top: Option<Entity>| {
        std::iter::successors(Some(e), |&n| w.parent(n)).any(|n| Some(n) == top)
    };
    // Shown as written: what the player typed into a text field, the files the file dialog
    // lists, colour codes and the language menu's tag for `en-XA`, which no table names. A
    // field's placeholder is still checked: the label inside the field draws it.
    let as_written = |e: Entity| {
        w.get::<luna::luna_ui::UiLineEdit>(e).is_some()
            || w.get::<luna::luna_ui::UiTextEdit>(e).is_some()
            || under(e, ui.file_dialog)
            || under(e, ui.flow)
    };
    let code = |s: &str| s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit());
    let unbound: Vec<String> = nodes
        .into_iter()
        .filter(|&e| !as_written(e))
        .flat_map(|e| texts_of(&app, e))
        .filter(|s| s.chars().any(|c| c.is_ascii_alphabetic()))
        .filter(|s| {
            !s.starts_with('«') && !["scene.json", "en-XA"].contains(&s.as_str()) && !code(s)
        })
        .collect();
    assert!(unbound.is_empty(), "text outside the tables: {unbound:?}");
}

/// The demo's Chinese font, cut to GB 2312 and the tables' characters.
const CHINESE_FONT: &str = "fonts/NotoSansCJKsc-Regular-subset.woff2";

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for item in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(item.file_name());
        if item.file_name() == ".luna-cache" {
            continue;
        }
        if item.file_type().unwrap().is_dir() {
            copy(&item.path(), &target);
        } else {
            std::fs::copy(item.path(), target).unwrap();
        }
    }
}

/// Cooks the demo's `web` package from a copy of its project in `dir`: the pack and what
/// `asset.pack` reported.
fn cook_web(dir: &str) -> (Pack, Value) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(dir);
    let _ = std::fs::remove_dir_all(&dir);
    let root = dir.join("assets");
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"), &root);
    let renderer = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    let mut app = luna_demo::app_in(renderer, root.to_str().unwrap());
    let out = app.invoke("asset.pack", json!({ "package": "web" }));
    let out = out.unwrap_or_else(|e| panic!("{e}"));
    let pack = Pack::read(std::fs::read(dir.join("web/pkg/demo.lpk")).unwrap()).unwrap();
    (pack, out)
}

/// The font file the pack carries for `path`: what the game on the pack loads.
fn packed_font(pack: &Pack, path: &str) -> Vec<u8> {
    let mut game = App::new();
    game.add_module(luna::luna_scene::SceneModule).unwrap();
    let nowhere = concat!(env!("CARGO_TARGET_TMPDIR"), "/no-such-project");
    let assets = luna::luna_scene::AssetsModule::new(nowhere).with_packs(vec![pack.clone()]);
    game.add_module(assets).unwrap();
    game.add_module(luna::luna_ui::UiModule::default()).unwrap();
    let font = luna::luna_scene::load_path(&mut game.registry, path).unwrap();
    let data = game.registry.blob_id(text::FONT_DATA_BLOB).unwrap();
    game.registry.blob(font, data).unwrap().to_vec()
}

/// Which of `chars` the font file has a glyph for.
fn has(font: &[u8], chars: &str) -> String {
    let mut db = luna_text::FontDb::new();
    let id = db.load(font.to_vec()).unwrap()[0];
    chars
        .chars()
        .filter(|&c| db.glyph_index(id, c) != 0)
        .collect()
}

#[test]
fn the_web_pack_carries_both_languages_and_the_cut_chinese_font() {
    let (pack, out) = cook_web("demo-web-languages");
    let languages: Vec<&str> = (out["languages"].as_array().unwrap().iter())
        .map(|l| l["language"].as_str().unwrap())
        .collect();
    assert_eq!(languages, ["en", "zh-CN"], "{out}");
    let font = json!({ "key": "zh-CN", "font": CHINESE_FONT, "whole": false });
    let fonts = out["fonts"].as_array().unwrap();
    assert_eq!(fonts.len(), 1, "{fonts:?}");
    for field in ["key", "font", "whole"] {
        assert_eq!(fonts[0][field], font[field], "{fonts:?}");
    }
    // No message has a character the font lacks (the base set's tatweel it may).
    assert_eq!(out["lacking"], json!([]));

    let entries: Vec<(&str, &str)> = pack.entries().map(|e| (e.path, e.kind)).collect();
    for entry in [
        ("strings/en.strings.json", "strings"),
        ("strings/zh-CN.strings.json", "strings"),
        (CHINESE_FONT, "import"),
        ("fonts/LICENSE.NotoSansCJK.txt", "raw"),
    ] {
        assert!(entries.contains(&entry), "{entry:?} in {entries:?}");
    }
    // Cut: a character of GB 2312 that no table says is not packed.
    let source = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/fonts/NotoSansCJKsc-Regular-subset.woff2"
    ));
    assert_eq!(has(&source.unwrap(), "鼎"), "鼎");
    assert_eq!(has(&packed_font(&pack, CHINESE_FONT), "鼎"), "");
}

#[test]
fn every_chinese_character_of_the_tables_is_in_the_packed_font() {
    let (pack, _) = cook_web("demo-web-characters");
    let font = packed_font(&pack, CHINESE_FONT);
    let ui = concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/luna-ui/strings");
    let mut chars: Vec<char> = Vec::new();
    for table in [
        format!("{STRINGS}/zh-CN.strings.toml"),
        format!("{ui}/zh-CN.strings.toml"),
    ] {
        let table = std::fs::read_to_string(table).unwrap();
        for (_, m) in messages(&table) {
            let forms = m.iter().filter(|(k, _)| *k != "source");
            chars.extend(forms.flat_map(|(_, v)| v.as_str().unwrap_or("").chars()));
        }
    }
    chars.retain(|c| !c.is_whitespace());
    chars.sort();
    chars.dedup();
    let all: String = chars.into_iter().collect();
    assert!(all.contains('渲') && all.contains('确'), "{all}");
    assert_eq!(has(&font, &all), all, "the packed font has every character");
}

#[test]
fn a_switch_before_the_first_frame_reaches_the_flow_and_the_menu() {
    let mut app = unstepped(&["en-US"]);
    luna::luna_i18n::set_language(&mut app.registry, "zh-CN").unwrap();
    for _ in 0..3 {
        frame(&mut app);
    }
    let chinese = ["流式布局", "会把", "子控件", "排到", "更多的", "行", "上"];
    assert_eq!(flow_words(&mut app), chinese);
    let menu = widgets(&app).language.unwrap();
    assert_eq!(text::shown(&app.registry, menu), "简体中文");
}

/// The menu's items as shown.
fn menu_items(app: &App) -> Vec<String> {
    let menu = widgets(app).language.unwrap();
    let items = option_items(&app.registry, menu);
    items
        .into_iter()
        .map(|i| text::shown(&app.registry, i))
        .collect()
}

#[test]
fn the_language_menu_lists_the_languages_the_project_lists() {
    // A project listing English only, its Chinese table still on disk.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("demo-english-only");
    let _ = std::fs::remove_dir_all(&dir);
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"), &dir);
    let project = std::fs::read_to_string(dir.join("project.luna")).unwrap();
    let project = project.replace("languages = [en, zh-CN]", "languages = [en]");
    let project = project
        .replace("[fonts]\n", "")
        .replace("zh-CN = [@fonts/", "// [@fonts/");
    std::fs::write(dir.join("project.luna"), project).unwrap();
    luna::luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = luna_demo::app_in(null_renderer(), dir.to_str().unwrap());
    for _ in 0..3 {
        frame(&mut app);
    }
    assert_eq!(luna::luna_i18n::languages(&app.registry), ["en"]);
    assert_eq!(menu_items(&app), ["English"]);
}

#[test]
fn in_a_language_the_game_does_not_list_the_menu_shows_its_tag() {
    let mut app = demo(&["en-US"]);
    switch(&mut app, "en-XA");
    let menu = widgets(&app).language.unwrap();
    assert_eq!(text::shown(&app.registry, menu), "en-XA");
    assert_eq!(menu_items(&app), ["«Éñĝļíšĥ~~~»", "«简体中文~~»", "en-XA"]);
    switch(&mut app, "en");
    assert_eq!(text::shown(&app.registry, menu), "English");
    assert_eq!(menu_items(&app), ["English", "简体中文"]);
}

#[test]
fn in_en_xa_the_panel_stays_inside_the_window() {
    let mut app = demo(&["en-US"]);
    switch(&mut app, "en-XA");
    let panel = widgets(&app).panel.unwrap();
    let w = &mut app.registry;
    let mut outside = Vec::new();
    w.query::<(Entity, &UiGlobal, &UiRect)>()
        .for_each(w, |(e, g, r)| {
            let (left, right) = (g.xform[4], g.xform[4] + r.size[0]);
            if g.flags & GLOBAL_VISIBLE_IN_TREE != 0 && (left < -0.5 || right > 1280.5) {
                outside.push((e, left, right));
            }
        });
    let w = &app.registry;
    let under_panel =
        |e: Entity| std::iter::successors(Some(e), |&n| w.parent(n)).any(|n| n == panel);
    let outside: Vec<_> = (outside.into_iter())
        .filter(|(e, _, _)| under_panel(*e))
        .map(|(e, l, r)| (text::shown(w, e), l, r))
        .collect();
    assert!(
        outside.is_empty(),
        "nodes past the window's sides: {outside:?}"
    );
}

#[test]
fn the_panel_module_requires_the_platform_whose_title_it_sets() {
    use luna::Module;
    let manifest = luna_demo::UiPanelModule.manifest();
    let required: Vec<&str> = manifest.requires.iter().map(|r| r.name.as_str()).collect();
    assert!(required.contains(&"luna.platform"), "{required:?}");
}
