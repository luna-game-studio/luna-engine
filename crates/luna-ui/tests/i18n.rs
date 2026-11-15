//! UI text bound to messages of `luna.i18n`: labels, tooltips, accessibility names,
//! placeholders, rich text, tree cells and tab titles show the active language and follow a
//! switch in its frame.

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest, StringsFile};
use luna_ecs::Entity;
use luna_i18n::{I18nModule, args, msg};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::menu::{self, CHECKABLE_RADIO};
use luna_ui::widgets::menu_button::{menu_bar_add_menu, option_add_item};
use luna_ui::*;

const EN: &str = r#"{"demo": {
    "start": {"text": "Start"},
    "tip": {"text": "Starts the game"},
    "ok": {"text": "OK"},
    "keys": {"one": "You found {count} key.", "other": "You found {count} keys."},
    "physics": {"text": "Physics"},
    "settings": {"text": "{title} settings"},
    "search": {"text": "Search…"},
    "node": {"text": "Node"},
    "cube": {"text": "Cube"},
    "rich": {"text": "[b]luna[/b] draws its own [color=#7fd4ff]rich text[/color]"}
}}"#;

const ZH: &str = r#"{"demo": {
    "start": {"text": "开始"},
    "tip": {"text": "开始游戏"},
    "ok": {"text": "OK"},
    "keys": {"other": "你找到了 {count} 把钥匙。"},
    "physics": {"text": "物理"},
    "settings": {"text": "{title}设置"},
    "search": {"text": "搜索…"},
    "node": {"text": "节点"},
    "cube": {"text": "立方体"},
    "rich": {"text": "[b]luna[/b] 自己绘制[color=#7fd4ff]富文本[/color]"}
}}"#;

const AR: &str = r#"{"demo": {"start": {"text": "ابدأ"}}}"#;

/// The module `demo`, whose tables hold the messages the tests show.
struct Demo;

impl Module for Demo {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("demo", "1.0.0")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
    fn strings(&self) -> Vec<StringsFile> {
        vec![
            StringsFile::Embedded("strings/en.strings.json", EN),
            StringsFile::Embedded("strings/zh-CN.strings.json", ZH),
            StringsFile::Embedded("strings/ar.strings.json", AR),
        ]
    }
}

/// The UI harness with `luna.i18n` and the demo's tables, in English.
fn ui() -> UiTestApp {
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut ui = UiTestApp::new();
    ui.app.add_module(I18nModule::default()).unwrap();
    ui.app.add_module(Demo).unwrap();
    ui
}

/// Asks for `tag` and runs the frame that switches to it.
fn switch(ui: &mut UiTestApp, tag: &str) {
    luna_i18n::set_language(ui.registry(), tag).unwrap();
    ui.step();
}

#[test]
fn a_bound_label_shows_its_message_and_follows_a_switch() {
    let mut ui = ui();
    let root = ui.root;
    let l = ui.spawn("label", root);
    text::set_text(ui.registry(), l, msg("demo.start"));
    ui.step();
    assert_eq!(text::shown(ui.registry(), l), "Start");
    assert_eq!(
        text::text(ui.registry(), l),
        "",
        "the blob keeps what code wrote"
    );
    let english = ui.size(l);

    switch(&mut ui, "zh-CN");
    assert_eq!(text::shown(ui.registry(), l), "开始");
    assert_ne!(
        ui.size(l),
        english,
        "measured again in the frame of the switch"
    );
    switch(&mut ui, "en");
    assert_eq!(text::shown(ui.registry(), l), "Start");
    assert_eq!(ui.size(l), english);
}

#[test]
fn a_switch_measures_again_only_labels_whose_text_changed() {
    let mut ui = ui();
    let root = ui.root;
    let vbox = ui.spawn("vbox", root);
    let [start, ok, plain] = [(); 3].map(|_| ui.spawn("label", vbox));
    text::set_text(ui.registry(), start, msg("demo.start"));
    text::set_text(ui.registry(), ok, msg("demo.ok"));
    text::set_text(ui.registry(), plain, "luna");
    ui.step();

    switch(&mut ui, "zh-CN");
    let switched = layout_stats(&ui.app.registry).unwrap();
    assert_eq!(text::shown(ui.registry(), ok), "OK");
    assert_eq!(
        switched.shaped_paragraphs, 1,
        "only the label whose text changed is shaped again"
    );
    text::set_text(ui.registry(), plain, "luna!");
    ui.step();
    let written = layout_stats(&ui.app.registry).unwrap();
    assert_eq!(
        switched.measured, written.measured,
        "the switch measures what writing one label's text does"
    );
}

#[test]
fn text_args_fill_placeholders_and_a_changed_argument_resolves_again() {
    let mut ui = ui();
    let root = ui.root;
    let [keys, title] = [(); 2].map(|_| ui.spawn("label", root));
    let w = ui.registry();
    text::set_text(w, keys, msg("demo.keys").with(args! { count: 1 }));
    let physics = msg("demo.settings").with(args! { title: msg("demo.physics") });
    text::set_text(w, title, physics);
    ui.step();
    assert_eq!(text::shown(ui.registry(), keys), "You found 1 key.");
    assert_eq!(text::shown(ui.registry(), title), "Physics settings");
    let one = ui.size(keys);

    let w = ui.registry();
    let args = w.register_blob(text::TEXT_ARGS_BLOB);
    assert_eq!(w.blob(keys, args), Some(&br#"{"count":1}"#[..]));
    w.set_blob(keys, args, br#"{"count": 3}"#.to_vec());
    ui.step();
    assert_eq!(text::shown(ui.registry(), keys), "You found 3 keys.");
    assert_ne!(ui.size(keys), one, "measured again");

    switch(&mut ui, "zh-CN");
    assert_eq!(text::shown(ui.registry(), keys), "你找到了 3 把钥匙。");
    assert_eq!(text::shown(ui.registry(), title), "物理设置");
}

#[test]
fn each_binding_keeps_the_arguments_it_was_bound_with() {
    let mut ui = ui();
    let b = placed(&mut ui, "button");
    let keys = |count: i64| msg("demo.keys").with(args! { count: count });
    let w = ui.registry();
    text::set_text(w, b, keys(3));
    set_tooltip(w, b, msg("demo.tip"));
    a11y::set_name(w, b, keys(1));
    ui.step();
    let n = ui.a11y_tree().node(b).clone();
    assert_eq!(text::shown(ui.registry(), b), "You found 3 keys.");
    assert_eq!(n.label(), Some("You found 1 key."));
    assert_eq!(n.tooltip(), Some("Starts the game"));

    text::set_text(ui.registry(), b, msg("demo.start"));
    ui.step();
    assert_eq!(ui.a11y_tree().node(b).label(), Some("You found 1 key."));

    let t = placed(&mut ui, "tree");
    let w = ui.registry();
    set_tree_columns(w, t, 2).unwrap();
    let it = create_tree_item(w, t, None, -1).unwrap();
    set_item_text(w, it, 0, keys(2)).unwrap();
    set_item_text(w, it, 1, keys(5)).unwrap();
    ui.step();
    let both = ["You found 2 keys.", "You found 5 keys."];
    assert_eq!(item_texts(ui.registry(), it), both);
    set_item_text(ui.registry(), it, 1, msg("demo.cube")).unwrap();
    ui.step();
    assert_eq!(item_texts(ui.registry(), it), ["You found 2 keys.", "Cube"]);
}

/// The module `late`, whose English table is whatever `en` holds when it is enabled.
struct Late(std::sync::Arc<std::sync::Mutex<&'static str>>);

impl Module for Late {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("late", "1.0.0")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
    fn strings(&self) -> Vec<StringsFile> {
        let en = *self.0.lock().unwrap();
        vec![StringsFile::Embedded("strings/en.strings.json", en)]
    }
}

#[test]
fn bound_text_follows_tables_that_arrive_or_change_while_the_language_stays() {
    let mut ui = ui();
    let root = ui.root;
    let l = ui.spawn("label", root);
    text::set_text(ui.registry(), l, msg("late.start"));
    ui.step();
    assert_eq!(text::shown(ui.registry(), l), "late.start");

    let en = std::sync::Arc::new(std::sync::Mutex::new(
        r#"{"late": {"start": {"text": "Go"}}}"#,
    ));
    ui.app.add_module(Late(en.clone())).unwrap();
    ui.step();
    assert_eq!(
        text::shown(ui.registry(), l),
        "Go",
        "a module enabled later"
    );

    *en.lock().unwrap() = r#"{"late": {"start": {"text": "Begin"}}}"#;
    ui.app.reload_module("late").unwrap();
    ui.step();
    assert_eq!(text::shown(ui.registry(), l), "Begin", "a module reloaded");
}

#[test]
fn a_removed_binding_shows_the_element_s_own_text_again() {
    let mut ui = ui();
    let root = ui.root;
    let l = ui.spawn("label", root);
    text::set_text(ui.registry(), l, "own");
    ui.step();
    let own = ui.size(l);
    text::set_text(ui.registry(), l, msg("demo.start"));
    ui.step();
    assert_eq!(text::shown(ui.registry(), l), "Start");
    ui.registry().remove::<text::UiText>(l);
    ui.step();
    assert_eq!(text::shown(ui.registry(), l), "own");
    assert_eq!(ui.size(l), own, "measured again");
}

#[test]
fn a_despawned_bound_entity_leaves_no_text_behind() {
    let mut ui = ui();
    let root = ui.root;
    let gone = ui.spawn("label", root);
    text::set_text(ui.registry(), gone, msg("demo.start"));
    ui.step();
    ui.registry().despawn(gone);
    let next = ui.spawn("label", root);
    text::set_text(ui.registry(), next, "fresh");
    ui.step();
    assert_eq!(text::shown(ui.registry(), gone), "");
    assert_eq!(text::shown(ui.registry(), next), "fresh");
}

#[test]
fn a_key_english_lacks_shows_the_key() {
    let mut ui = ui();
    let root = ui.root;
    let l = ui.spawn("label", root);
    text::set_text(ui.registry(), l, msg("demo.strat"));
    ui.step();
    assert_eq!(text::shown(ui.registry(), l), "demo.strat");
    switch(&mut ui, "zh-CN");
    assert_eq!(text::shown(ui.registry(), l), "demo.strat");
}

#[test]
fn i18n_check_names_a_bound_key_english_lacks() {
    let mut ui = ui();
    let root = ui.root;
    let l = ui.spawn("label", root);
    let w = ui.registry();
    text::set_text(w, l, msg("demo.strat"));
    w.register::<luna_scene::Name>();
    let name = w.intern("hud/start").0;
    w.insert(l, (luna_scene::Name { name },));
    let t = ui.spawn("tree", root);
    let w = ui.registry();
    let it = create_tree_item(w, t, None, -1).unwrap();
    set_item_text(w, it, 0, msg("demo.cub")).unwrap();
    set_column_title(w, t, 0, msg("demo.node")).unwrap();
    // A message argument is a key too.
    let s = ui.spawn("label", root);
    let w = ui.registry();
    text::set_text(
        w,
        s,
        msg("demo.settings").with(args! { title: msg("demo.physcs") }),
    );
    ui.step();
    let out = ui.app.invoke("i18n.check", serde_json::json!({})).unwrap();
    assert_eq!(out["ok"], false, "{out:#}");
    // The test's tables, written without `source`, have problems of their own.
    let bound: Vec<&serde_json::Value> = (out["problems"].as_array().unwrap().iter())
        .filter(|p| p["at"].as_str().unwrap().starts_with("entity "))
        .collect();
    assert_eq!(
        serde_json::json!(bound),
        serde_json::json!([
            { "at": "entity hud/start", "message": "no message \"demo.strat\"; nearest: demo.start" },
            { "at": format!("entity {}", it.to_bits()),
              "message": "no message \"demo.cub\"; nearest: demo.cube" },
            { "at": format!("entity {}", s.to_bits()),
              "message": "no message \"demo.physcs\"; nearest: demo.physics" },
        ]),
        "{out:#}"
    );
}

/// The `entity …` problems of `i18n.check` in `app`.
fn bound_problems(app: &mut luna_app::App) -> Vec<serde_json::Value> {
    let out = app.invoke("i18n.check", serde_json::json!({})).unwrap();
    let problems = out["problems"].as_array().unwrap().iter();
    problems
        .filter(|p| p["at"].as_str().unwrap().starts_with("entity "))
        .cloned()
        .collect()
}

#[test]
fn the_bound_key_check_is_each_app_s_own_and_ends_with_luna_ui() {
    let mut ui = ui();
    let root = ui.root;
    let l = ui.spawn("label", root);
    text::set_text(ui.registry(), l, msg("demo.strat"));
    ui.step();
    let before = bound_problems(&mut ui.app);
    assert_eq!(before.len(), 1, "{before:?}");

    // Another App in the same process, without luna.ui: no luna.ui keys, no component gained.
    let mut other = luna_app::App::new();
    other.add_module(I18nModule::default()).unwrap();
    let components = other.registry.components().count();
    assert_eq!(bound_problems(&mut other), Vec::<serde_json::Value>::new());
    assert_eq!(other.registry.components().count(), components);
    assert_eq!(
        bound_problems(&mut ui.app),
        before,
        "the order is the App's own"
    );

    ui.app.unload_module(UI).unwrap();
    assert_eq!(bound_problems(&mut ui.app), Vec::<serde_json::Value>::new());
}

/// A node of `kind` at (100, 100), 50 × 50, under the screen root.
fn placed(ui: &mut UiTestApp, kind: &str) -> Entity {
    let root = ui.root;
    let e = ui.spawn(kind, root);
    set_position(ui.registry(), e, [100.0, 100.0], false).unwrap();
    set_size(ui.registry(), e, [50.0, 50.0], false).unwrap();
    e
}

/// The text of the tooltip window shown.
fn tooltip(ui: &mut UiTestApp) -> Option<String> {
    let w = windows(ui.registry())
        .into_iter()
        .find(|&w| ui.get::<UiWindow>(w).flags & WINDOW_MOUSE_PASSTHROUGH != 0)?;
    let label = tree::children(ui.registry(), w)[0];
    Some(text::shown(ui.registry(), label))
}

#[test]
fn a_bound_tooltip_and_accessibility_name_follow_the_language() {
    let mut ui = ui();
    let s = settings_entity(ui.registry()).unwrap();
    ui.get_mut::<UiSettings>(s).tooltip_delay = 0.0;
    let b = placed(&mut ui, "button");
    let w = ui.registry();
    text::set_text(w, b, ">");
    set_tooltip(w, b, msg("demo.tip"));
    a11y::set_name(w, b, msg("demo.start"));
    ui.step();
    let n = ui.a11y_tree().node(b).clone();
    assert_eq!(
        (n.label(), n.tooltip()),
        (Some("Start"), Some("Starts the game"))
    );
    ui.mouse_motion([110.0, 110.0]);
    assert_eq!(tooltip(&mut ui).as_deref(), Some("Starts the game"));

    switch(&mut ui, "zh-CN");
    let n = ui.a11y_tree().node(b).clone();
    assert_eq!((n.label(), n.tooltip()), (Some("开始"), Some("开始游戏")));
    ui.mouse_motion([111.0, 111.0]);
    ui.mouse_motion([112.0, 112.0]);
    assert_eq!(tooltip(&mut ui).as_deref(), Some("开始游戏"));

    let w = ui.registry();
    set_tooltip(w, b, "plain");
    a11y::set_name(w, b, "named");
    ui.step();
    let n = ui.a11y_tree().node(b).clone();
    assert_eq!((n.label(), n.tooltip()), (Some("named"), Some("plain")));
}

#[test]
fn the_accessibility_tree_announces_the_resolved_text() {
    let mut ui = ui();
    let label = placed(&mut ui, "label");
    let button = placed(&mut ui, "button");
    text::set_text(ui.registry(), label, msg("demo.start"));
    text::set_text(ui.registry(), button, msg("demo.ok"));
    ui.step();
    let services = |ui: &mut UiTestApp| luna_platform_module::services(ui.registry()).unwrap();
    services(&mut ui).activate_a11y();
    ui.input(vec![]);
    let mut mirror = a11y::A11yTree::default();
    for u in services(&mut ui).take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror.node(label).value(), Some("Start"));
    assert_eq!(mirror.node(button).label(), Some("OK"));

    switch(&mut ui, "zh-CN");
    let updates = services(&mut ui).take_a11y_updates();
    let ids: Vec<_> = updates
        .iter()
        .flat_map(|u| u.nodes.iter().map(|n| n.0))
        .collect();
    assert_eq!(
        ids,
        [a11y::node_id(label)],
        "the reader gets the label whose text changed"
    );
    for u in updates {
        mirror.apply(u);
    }
    assert_eq!(mirror.node(label).value(), Some("开始"));
    assert_eq!(mirror, ui.a11y_tree());
}

/// What each part of `e` named `part` shows.
fn part_texts(ui: &mut UiTestApp, e: Entity, part: &str) -> Vec<String> {
    let name = ui.registry().intern(part).0;
    let mut found = vec![];
    let mut q = ui.registry().query::<(Entity, &UiPart)>();
    q.for_each(ui.registry(), |(p, u)| {
        if u.owner == Some(e) && u.part == name {
            found.push(p);
        }
    });
    found
        .into_iter()
        .map(|p| text::shown(ui.registry(), p))
        .collect()
}

fn part_text(ui: &mut UiTestApp, e: Entity, part: &str) -> String {
    part_texts(ui, e, part).pop().expect("the part")
}

#[test]
fn a_line_edit_key_binds_its_placeholder_and_leaves_the_player_text_alone() {
    let mut ui = ui();
    let field = placed(&mut ui, "line_edit");
    text::set_text(ui.registry(), field, msg("demo.search"));
    ui.step();
    assert_eq!(part_text(&mut ui, field, "text"), "Search…");
    assert_eq!(ui.a11y_tree().node(field).placeholder(), Some("Search…"));
    switch(&mut ui, "zh-CN");
    assert_eq!(part_text(&mut ui, field, "text"), "搜索…");

    ui.click([110.0, 120.0]);
    ui.text("luna");
    switch(&mut ui, "en");
    assert_eq!(text::text(ui.registry(), field), "luna");
    assert_eq!(text::shown(ui.registry(), field), "luna");
    assert_eq!(part_text(&mut ui, field, "text"), "luna");
    let n = ui.a11y_tree().node(field).clone();
    assert_eq!(
        (n.value(), n.placeholder()),
        (Some("luna"), Some("Search…"))
    );
}

#[test]
fn plain_text_written_to_a_field_keeps_its_placeholder_binding() {
    let mut ui = ui();
    for kind in ["line_edit", "text_edit"] {
        let field = placed(&mut ui, kind);
        text::set_text(ui.registry(), field, msg("demo.search"));
        text::set_text(ui.registry(), field, "luna");
        text::set_text(ui.registry(), field, "");
        ui.step();
        let placeholder = |ui: &mut UiTestApp| {
            let n = ui.a11y_tree().node(field).clone();
            n.placeholder().map(str::to_string)
        };
        assert_eq!(placeholder(&mut ui).as_deref(), Some("Search…"), "{kind}");
        switch(&mut ui, "zh-CN");
        assert_eq!(placeholder(&mut ui).as_deref(), Some("搜索…"), "{kind}");
        switch(&mut ui, "en");
    }
}

#[test]
fn a_rich_text_key_binds_its_bbcode_and_keeps_its_tags() {
    let mut ui = ui();
    let r = placed(&mut ui, "rich_text_label");
    ui.get_mut::<UiRichText>(r).bbcode = true;
    text::set_text(ui.registry(), r, msg("demo.rich"));
    ui.step();
    let parsed = |ui: &mut UiTestApp| rich_text_parsed_text(ui.registry(), r).unwrap();
    assert_eq!(parsed(&mut ui), "luna draws its own rich text");
    switch(&mut ui, "zh-CN");
    assert_eq!(parsed(&mut ui), "luna 自己绘制富文本");
}

#[test]
fn rich_text_with_language_zero_shapes_in_the_active_language() {
    let mut ui = ui();
    let [own, ja] = [(); 2].map(|_| placed(&mut ui, "rich_text_label"));
    text::set_text(ui.registry(), own, "luna");
    text::set_text(ui.registry(), ja, "luna");
    let tag = ui.registry().intern("ja").0;
    ui.get_mut::<UiRichText>(ja).language = tag;
    ui.step();
    let language = |ui: &mut UiTestApp, e| {
        rich_text_read(ui.registry(), e, |_, l| {
            l.paras[0].language().map(str::to_string)
        })
        .unwrap()
    };
    assert_eq!(language(&mut ui, own).as_deref(), Some("en"));
    switch(&mut ui, "zh-CN");
    assert_eq!(language(&mut ui, own).as_deref(), Some("zh-CN"));
    assert_eq!(language(&mut ui, ja).as_deref(), Some("ja"));
}

#[test]
fn tree_columns_bind_through_text_keys_and_an_edited_cell_loses_its_key() {
    let mut ui = ui();
    let root = ui.root;
    let t = ui.spawn("tree", root);
    set_size(ui.registry(), t, [300.0, 200.0], false).unwrap();
    let c = ui.get_mut::<UiTree>(t);
    (c.columns, c.column_titles_visible) = (2, true);
    let w = ui.registry();
    set_column_title(w, t, 0, msg("demo.node")).unwrap();
    set_column_title(w, t, 1, "Visible").unwrap();
    let it = create_tree_item(w, t, None, -1).unwrap();
    set_item_text(w, it, 0, msg("demo.cube")).unwrap();
    set_item_text(w, it, 1, "yes").unwrap();
    ui.step();
    let w = ui.registry();
    assert_eq!(column_titles(w, t), ["Node", "Visible"]);
    assert_eq!(item_texts(w, it), ["Cube", "yes"]);
    let keys = w.register_blob(text::TEXT_KEYS_BLOB);
    assert_eq!(w.blob(it, keys), Some(&b"demo.cube"[..]));

    switch(&mut ui, "zh-CN");
    let w = ui.registry();
    assert_eq!(column_titles(w, t), ["节点", "Visible"]);
    assert_eq!(item_texts(w, it), ["立方体", "yes"]);
    let mut cells = part_texts(&mut ui, t, TREE_CELL_PART);
    cells.extend(part_texts(&mut ui, t, TREE_TITLE_PART));
    assert!(
        cells.contains(&"立方体".into()) && cells.contains(&"节点".into()),
        "{cells:?}"
    );
    assert_eq!(ui.a11y_tree().node(it).label(), Some("立方体, yes"));

    // The player edits the first cell: it keeps what was typed in every language.
    let w = ui.registry();
    set_cell_mode(w, it, 0, CELL_MODE_STRING).unwrap();
    let mut cell = item_cell(w, it, 0).unwrap();
    cell.editable = true;
    set_item_cell(w, it, 0, cell).unwrap();
    select_cell(w, it, 0).unwrap();
    ui.step();
    assert!(edit_selected(ui.registry(), t).unwrap());
    ui.step();
    ui.text("Box");
    ui.key("Enter", true);
    ui.step();
    switch(&mut ui, "en");
    let w = ui.registry();
    assert_eq!(item_texts(w, it), ["Box", "yes"]);
    assert!(
        w.blob(it, keys).is_none_or(|b| b.is_empty()),
        "the column's key is gone"
    );
}

#[test]
fn a_tree_whose_only_binding_is_a_column_title_shows_it_after_a_switch() {
    let mut ui = ui();
    let root = ui.root;
    let t = ui.spawn("tree", root);
    set_size(ui.registry(), t, [300.0, 200.0], false).unwrap();
    let c = ui.get_mut::<UiTree>(t);
    (c.columns, c.column_titles_visible) = (1, true);
    set_column_title(ui.registry(), t, 0, msg("demo.node")).unwrap();
    let it = create_tree_item(ui.registry(), t, None, -1).unwrap();
    set_item_text(ui.registry(), it, 0, "cube").unwrap();
    ui.step();
    assert_eq!(part_texts(&mut ui, t, TREE_TITLE_PART), ["Node"]);
    switch(&mut ui, "zh-CN");
    assert_eq!(part_texts(&mut ui, t, TREE_TITLE_PART), ["节点"]);
}

#[test]
fn a_tab_container_page_key_titles_its_tab() {
    let mut ui = ui();
    let c = placed(&mut ui, "tab_container");
    set_size(ui.registry(), c, [300.0, 200.0], false).unwrap();
    let [named, bound] = [(); 2].map(|_| ui.spawn("control", c));
    let w = ui.registry();
    let name = w.register_blob(NAME_BLOB);
    w.set_blob(named, name, b"Scene".to_vec());
    text::set_text(w, bound, msg("demo.physics"));
    ui.step();
    let titles = |ui: &mut UiTestApp| [0, 1].map(|i| tab_title(ui.registry(), c, i));
    assert_eq!(titles(&mut ui), ["Scene", "Physics"]);
    switch(&mut ui, "zh-CN");
    assert_eq!(titles(&mut ui), ["Scene", "物理"]);
}

#[test]
fn a_page_whose_key_goes_titles_its_tab_by_its_name_again() {
    let mut ui = ui();
    let c = placed(&mut ui, "tab_container");
    set_size(ui.registry(), c, [300.0, 200.0], false).unwrap();
    let page = ui.spawn("control", c);
    let w = ui.registry();
    let name = w.register_blob(NAME_BLOB);
    w.set_blob(page, name, b"Page".to_vec());
    let physics = msg("demo.settings").with(args! { title: msg("demo.physics") });
    text::set_text(w, page, physics);
    ui.step();
    assert_eq!(tab_title(ui.registry(), c, 0), "Physics settings");
    switch(&mut ui, "zh-CN");
    assert_eq!(tab_title(ui.registry(), c, 0), "物理设置");

    ui.registry().remove::<text::UiText>(page);
    ui.step();
    assert_eq!(tab_title(ui.registry(), c, 0), "Page");
    switch(&mut ui, "en");
    assert_eq!(tab_title(ui.registry(), c, 0), "Page");
}

#[test]
fn a_helper_given_a_message_binds_and_given_plain_text_clears_the_binding() {
    let mut ui = ui();
    let root = ui.root;
    let w = ui.registry();
    let label = spawn(w, "label", Some(root)).unwrap();
    let popup = spawn(w, "popup_menu", None).unwrap();
    let item = menu::add_item(w, popup, msg("demo.ok"), -1).unwrap();
    let radio = menu::add_check_item(w, popup, msg("demo.start"), -1, CHECKABLE_RADIO).unwrap();
    let bar = spawn(w, "tab_bar", Some(root)).unwrap();
    let tab = add_tab(w, bar, msg("demo.physics")).unwrap();
    let option = spawn(w, "option_button", Some(root)).unwrap();
    option_add_item(w, option, msg("demo.start"), None, -1).unwrap();
    let menus = spawn(w, "menu_bar", Some(root)).unwrap();
    let menu = menu_bar_add_menu(w, menus, msg("demo.physics")).unwrap();
    let dialog = spawn(w, "accept_dialog", None).unwrap();
    let cancel = add_dialog_cancel_button(w, dialog, msg("demo.start")).unwrap();
    text::set_text(w, label, msg("demo.start"));
    let start = w.intern("demo.start").0;
    assert_eq!(w.get::<text::UiText>(label).unwrap().key, start);
    ui.step();
    let shown = |ui: &mut UiTestApp| {
        let parts = [item, radio].map(|i| part_text(ui, i, menu::ITEM_TEXT_PART));
        let w = ui.registry();
        let nodes = [label, tab, option, menu, cancel].map(|e| text::shown(w, e));
        (parts, nodes)
    };
    assert_eq!(
        shown(&mut ui),
        (
            ["OK".into(), "Start".into()],
            ["Start", "Physics", "Start", "Physics", "Start"].map(String::from)
        )
    );
    switch(&mut ui, "zh-CN");
    assert_eq!(
        shown(&mut ui),
        (
            ["OK".into(), "开始".into()],
            ["开始", "物理", "开始", "物理", "开始"].map(String::from)
        )
    );

    let w = ui.registry();
    text::set_text(w, label, "luna");
    assert_eq!(w.get::<text::UiText>(label).unwrap().key, 0);
    ui.step();
    switch(&mut ui, "en");
    assert_eq!(text::shown(ui.registry(), label), "luna");
}

#[test]
fn right_to_left_layout_follows_the_active_language() {
    let mut ui = ui();
    let root = ui.root;
    let holder = placed(&mut ui, "control");
    let bound = ui.spawn("label", holder);
    text::set_text(ui.registry(), bound, msg("demo.start"));
    // A row of plain text, which no switch changes.
    let row = ui.spawn("hbox", root);
    set_size(ui.registry(), row, [200.0, 30.0], false).unwrap();
    let [a, b] = [(); 2].map(|_| ui.spawn("label", row));
    text::set_text(ui.registry(), a, "a");
    text::set_text(ui.registry(), b, "b");
    ui.step();
    let rtl = |ui: &UiTestApp| ui.get::<UiGlobal>(b).flags & GLOBAL_RTL != 0;
    assert!(!rtl(&ui) && ui.position(a)[0] < ui.position(b)[0]);

    switch(&mut ui, "ar");
    assert_eq!(text::shown(ui.registry(), bound), "ابدأ");
    assert!(rtl(&ui), "right to left in the frame of the switch");
    assert!(
        ui.position(a)[0] > ui.position(b)[0],
        "the row runs from the right"
    );
    switch(&mut ui, "zh-CN");
    assert!(!rtl(&ui) && ui.position(a)[0] < ui.position(b)[0]);
}

#[test]
fn ui_find_matches_the_resolved_text() {
    let mut ui = ui();
    let l = placed(&mut ui, "label");
    text::set_text(ui.registry(), l, msg("demo.start"));
    ui.step();
    let find = |ui: &mut UiTestApp, s: &str| {
        let found = ui.app.invoke("ui.find", serde_json::json!({ "text": s }));
        found.unwrap()["nodes"].as_array().unwrap().clone()
    };
    let nodes = find(&mut ui, "Sta");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["entity"], l.to_bits());
    assert_eq!(nodes[0]["text"], "Start");
    assert_eq!(
        nodes[0]["rect"],
        serde_json::json!([100.0, 100.0, 50.0, 50.0])
    );
    assert!(
        find(&mut ui, "demo.start").is_empty(),
        "the key is not what it shows"
    );

    switch(&mut ui, "zh-CN");
    assert_eq!(find(&mut ui, "开始")[0]["entity"], l.to_bits());
    assert!(find(&mut ui, "Start").is_empty());
}

#[test]
fn text_args_are_a_table_in_entity_files() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-i18n-text-args");
    std::fs::create_dir_all(&root).unwrap();
    let mut app = luna_app::App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_scene::AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(UiImportModule).unwrap();
    let args = serde_json::json!({ "count": 3, "title": { "key": "demo.physics" } });
    let scene = serde_json::json!({ "scene": {
        "UiText": { "key": "demo.keys" },
        "text_args": args,
    }});
    let loaded = app.invoke("scene.load", serde_json::json!({ "scene": scene }));
    let e = Entity::from_bits(loaded.unwrap()["root"].as_u64().unwrap()).unwrap();
    let blob = app.registry.blob_id(text::TEXT_ARGS_BLOB).unwrap();
    let held: serde_json::Value =
        serde_json::from_slice(app.registry.blob(e, blob).unwrap()).unwrap();
    assert_eq!(held, args, "the blob holds the arguments as a JSON object");
    let saved = app.invoke("scene.save", serde_json::json!({ "root": e.to_bits() }));
    assert_eq!(saved.unwrap()["scene"]["text_args"], args);
}

#[test]
fn a_switch_repaints_a_bound_label_whose_size_stays() {
    use luna_renderer::{Backend, RendererConfig, RendererModule, Target, UiDrawData};
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = luna_app::App::new();
    let target = Target::Offscreen {
        width: 200,
        height: 200,
    };
    let config = RendererConfig {
        target,
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(I18nModule::default()).unwrap();
    app.add_module(Demo).unwrap();
    set_screen_size(&mut app.registry, [200.0; 2], 1.0);
    let root = screen_root(&mut app.registry);
    let l = spawn(&mut app.registry, "label", root).unwrap();
    app.registry.get_mut::<UiPlace>(l).unwrap().offsets = [0.0, 0.0, 200.0, 100.0];
    text::set_text(&mut app.registry, l, msg("demo.start"));
    let drawn = |app: &mut luna_app::App| {
        app.update();
        let root = screen_root(&mut app.registry).unwrap();
        UiDrawData::read(&app.registry, root).order.len()
    };
    let english = drawn(&mut app);
    assert_eq!(english, "Start".len());
    luna_i18n::set_language(&mut app.registry, "zh-CN").unwrap();
    assert_ne!(
        drawn(&mut app),
        english,
        "the glyphs of the new text are drawn"
    );
}
