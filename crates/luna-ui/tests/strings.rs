//! luna-ui's built-in text: its own string tables in English and Chinese, the words every
//! widget shows or announces bound to them, and English where `luna.i18n` is not loaded.

use luna_app::{Module, StringsFile};
use luna_ecs::Entity;
use luna_i18n::I18nModule;
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::range::{PERCENTAGE_PART, UiRange, set_value};
use luna_ui::*;

/// The UI harness with `luna.i18n`, showing `language`.
fn ui_in(language: &str) -> UiTestApp {
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut ui = UiTestApp::new();
    ui.app.add_module(I18nModule::default()).unwrap();
    switch(&mut ui, language);
    ui
}

/// Asks for `tag` and runs the frame that switches to it.
fn switch(ui: &mut UiTestApp, tag: &str) {
    luna_i18n::set_language(ui.registry(), tag).unwrap();
    ui.step();
}

/// The keys of a plural message's forms.
const PLURAL_FORMS: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// Each message of luna-ui's table in `language`: its id and its fields, from the JSON the
/// module hands `luna.i18n`.
fn table(language: &str) -> Vec<(String, serde_json::Map<String, serde_json::Value>)> {
    let name = format!("crates/luna-ui/strings/{language}.strings.toml");
    let json = UiModule::default()
        .strings()
        .into_iter()
        .find_map(|f| match f {
            StringsFile::Embedded(path, json) if path == name => Some(json),
            _ => None,
        })
        .unwrap_or_else(|| panic!("luna.ui has no table {name}"));
    let mut out = Vec::new();
    let mut todo = vec![(String::new(), serde_json::from_str(json).unwrap())];
    while let Some((id, value)) = todo.pop() {
        let serde_json::Value::Object(fields) = value else {
            continue;
        };
        let form = |k: &str| k == "text" || PLURAL_FORMS.contains(&k);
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

fn shown(ui: &mut UiTestApp, e: Entity) -> String {
    text::shown(ui.registry(), e)
}

#[test]
fn luna_ui_tables_pass_check_strings() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/strings");
    let report = luna_i18n::testing::check_strings(dir, "ui.")
        .unwrap_or_else(|problems| panic!("{}", problems.join("\n")));
    let zh: Vec<_> = report
        .languages
        .iter()
        .filter(|l| l.language == "zh-CN")
        .collect();
    assert_eq!(zh.len(), 1, "a Chinese table");
    assert!(
        zh[0].missing.is_empty() && zh[0].stale.is_empty(),
        "every message is translated and fresh: {zh:?}"
    );
    let english = table("en");
    assert!(!english.is_empty());
    let undescribed: Vec<&String> = english
        .iter()
        .filter(|(_, m)| {
            m.get("description")
                .and_then(|d| d.as_str())
                .is_none_or(str::is_empty)
        })
        .map(|(id, _)| id)
        .collect();
    assert!(
        undescribed.is_empty(),
        "described in English: {undescribed:?}"
    );
    // Without `luna.i18n` luna-ui fills its English text itself, and that reads `{name}` only.
    let unreadable: Vec<&String> = english
        .iter()
        .filter(|(_, m)| {
            m.get("text")
                .and_then(|t| t.as_str())
                .is_none_or(|t| t.contains("{{") || t.contains("}}"))
        })
        .map(|(id, _)| id)
        .collect();
    assert!(
        unreadable.is_empty(),
        "English without plural forms, `{{{{` or `}}}}`: {unreadable:?}"
    );
}

#[test]
fn dialog_buttons_say_ok_and_cancel_in_the_active_language() {
    let mut ui = ui_in("zh-CN");
    let d = spawn(ui.registry(), "confirmation_dialog", None).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    let ok = dialog_ok_button(ui.registry(), d).unwrap();
    let cancel = dialog_cancel_button(ui.registry(), d).unwrap();
    assert_eq!(
        (shown(&mut ui, ok), shown(&mut ui, cancel)),
        ("确定".into(), "取消".into())
    );
    switch(&mut ui, "en");
    assert_eq!(
        (shown(&mut ui, ok), shown(&mut ui, cancel)),
        ("OK".into(), "Cancel".into())
    );
}

#[test]
fn without_luna_i18n_built_in_text_reads_in_english() {
    let mut ui = UiTestApp::new();
    ui.step();
    let d = spawn(ui.registry(), "confirmation_dialog", None).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    let ok = dialog_ok_button(ui.registry(), d).unwrap();
    let cancel = dialog_cancel_button(ui.registry(), d).unwrap();
    assert_eq!(
        (shown(&mut ui, ok), shown(&mut ui, cancel)),
        ("OK".into(), "Cancel".into())
    );
}

/// The part of `e` named `name`.
fn part(ui: &mut UiTestApp, e: Entity, name: &str) -> Entity {
    let part = ui.registry().intern(name).0;
    tree::children(ui.registry(), e)
        .into_iter()
        .find(|&c| {
            ui.registry()
                .get::<UiPart>(c)
                .is_some_and(|x| x.part == part)
        })
        .unwrap_or_else(|| panic!("no part {name}"))
}

#[test]
fn a_progress_bar_shows_its_formatted_percentage_through_its_message() {
    let mut ui = ui_in("en");
    let root = ui.root;
    let p = ui.spawn("progress_bar", root);
    ui.get_mut::<UiRange>(p).allow_greater = true;
    set_value(ui.registry(), p, 1234.0).unwrap();
    ui.step();
    let l = part(&mut ui, p, PERCENTAGE_PART);
    assert_eq!(shown(&mut ui, l), "1,234%", "grouped as English groups");
    switch(&mut ui, "en-XA");
    assert_eq!(shown(&mut ui, l), "«1,234%~»");
    set_value(ui.registry(), p, 50.0).unwrap();
    ui.step();
    assert_eq!(shown(&mut ui, l), "«50%~»");
    let written = ui.registry().register::<text::UiText>();
    let mut log = ui.registry().track_changes(written);
    ui.step();
    let rewrites = ui.registry().read_changes(&mut log).map(<[_]>::to_vec);
    assert_eq!(
        rewrites,
        Some(vec![]),
        "a frame that changes nothing binds nothing again"
    );
}

#[test]
fn shortcut_key_names_come_from_the_tables() {
    use luna_ui::widgets::menu::{ITEM_ACCEL_PART, UiMenuItem, add_item};
    let mut ui = ui_in("en");
    let root = ui.root;
    let b = ui.spawn("menu_button", root);
    let p = luna_ui::widgets::menu_button::button_popup(ui.registry(), b).unwrap();
    let save = add_item(ui.registry(), p, "Save", 5).unwrap();
    let accel = ui.registry().intern("ctrl+shift+alt+meta+s").0;
    ui.get_mut::<UiMenuItem>(save).accel = accel;
    ui.step();
    let label = part(&mut ui, save, ITEM_ACCEL_PART);
    assert_eq!(shown(&mut ui, label), "Ctrl+Shift+Alt+Meta+S");
    switch(&mut ui, "en-XA");
    assert_eq!(
        shown(&mut ui, label),
        "«Çţŕļ~~»+«Šĥífţ~~»+«Àļţ~~»+«Méţà~~»+S",
        "every key name from the pseudo-locale's table"
    );
    switch(&mut ui, "zh-CN");
    assert_eq!(
        shown(&mut ui, label),
        "Ctrl+Shift+Alt+Meta+S",
        "Chinese keeps the names"
    );
}

/// A fresh folder under the temp folder holding a folder `sub` and a file `a.txt`.
fn folder(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("luna-strings-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.txt"), b"a").unwrap();
    dir.to_str().unwrap().to_string()
}

#[test]
fn the_file_dialog_titles_and_tooltips_follow_the_language() {
    let dir = folder("titles");
    let mut ui = ui_in("en");
    let d = spawn(ui.registry(), "file_dialog", None).unwrap();
    set_current_dir(ui.registry(), d, &dir).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    let refresh = ui.get::<UiFileDialogParts>(d).refresh.unwrap();
    let said = |ui: &mut UiTestApp| {
        let tree = ui.a11y_tree();
        let title = tree.node(d).label().map(String::from);
        (title, tree.node(refresh).tooltip().map(String::from))
    };
    let both = |title: &str, tip: &str| (Some(title.to_string()), Some(tip.to_string()));
    assert_eq!(said(&mut ui), both("Save a File", "Refresh files."));
    switch(&mut ui, "zh-CN");
    assert_eq!(said(&mut ui), both("保存文件", "刷新文件列表。"));
    ui.get_mut::<UiFileDialog>(d).file_mode = FILE_MODE_OPEN_FILE;
    ui.step();
    assert_eq!(said(&mut ui), both("打开文件", "刷新文件列表。"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_native_file_dialog_is_given_the_resolved_title() {
    let dir = folder("native");
    let mut ui = ui_in("zh-CN");
    let d = spawn(ui.registry(), "file_dialog", None).unwrap();
    ui.get_mut::<UiFileDialog>(d).file_mode = FILE_MODE_OPEN_DIR;
    ui.get_mut::<UiFileDialog>(d).use_native = true;
    set_current_dir(ui.registry(), d, &dir).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    let services = luna_platform_module::services(ui.registry()).unwrap();
    let request = services
        .file_dialog()
        .expect("the system's dialog was asked");
    assert_eq!(request.title, "打开文件夹");
    std::fs::remove_dir_all(dir).unwrap();
}

/// What the sweep writes itself, which no table holds: file and folder names, file types,
/// a menu item, graph titles and a port type, the fields' own text.
const OURS: [&str; 14] = [
    "a.txt",
    "sub",
    "Text (*.txt)",
    "Image (*.png)",
    "*.txt, *.png",
    "Store game",
    "Adder",
    "Multiplier",
    "Number",
    "slot body",
    "abc",
    "hello",
    "all of it",
    "Color(2, 0, 0)",
];

/// Every widget with built-in text, spawned and opened in a UI showing `language`: a
/// confirmation dialog, a file dialog in each mode, a colour picker in each shape and mode with
/// its swatches shown, a colour picker button, a graph edit with its toolbar and two connected
/// nodes, the context menus of a line edit, a text edit and a rich text label, a menu item with
/// a shortcut, a progress bar and three video players.
fn every_widget(language: &str, dir: &str) -> UiTestApp {
    use luna_platform::MouseButton::Right;
    use luna_ui::widgets::color_picker::*;
    let mut ui = ui_in(language);
    let root = ui.root;
    // The context menus open on a right click, before a dialog takes the pointer.
    for (kind, own) in [
        ("line_edit", "abc"),
        ("text_edit", "hello"),
        ("rich_text_label", "all of it"),
    ] {
        let e = ui.spawn(kind, root);
        text::set_text(ui.registry(), e, own);
        set_position(ui.registry(), e, [1500.0, 900.0], false).unwrap();
        set_size(ui.registry(), e, [200.0, 60.0], false).unwrap();
        if kind == "rich_text_label" {
            let r = ui.get_mut::<widgets::rich_text::UiRichText>(e);
            (r.selection_enabled, r.context_menu) = (true, true);
        }
        ui.step();
        ui.mouse_button([1510.0, 910.0], Right, true);
        ui.mouse_button([1510.0, 910.0], Right, false);
    }
    let w = ui.registry();

    // Not exclusive, so a graph node keeps the focus its selected slot needs.
    let d = spawn(w, "confirmation_dialog", None).unwrap();
    w.get_mut::<UiWindow>(d).unwrap().exclusive = false;
    popup_centered(w, d, [0.0; 2]).unwrap();
    let mut dialogs = Vec::new();
    for mode in 0..5 {
        let f = spawn(w, "file_dialog", None).unwrap();
        w.get_mut::<UiWindow>(f).unwrap().exclusive = false;
        dialogs.push(f);
        w.get_mut::<UiFileDialog>(f).unwrap().file_mode = mode;
        add_filter(w, f, "*.txt", "Text").unwrap();
        add_filter(w, f, "*.png", "Image").unwrap();
        set_current_dir(w, f, dir).unwrap();
        popup_centered(w, f, [0.0; 2]).unwrap();
    }

    let shapes = [
        SHAPE_HSV_RECTANGLE,
        SHAPE_HSV_WHEEL,
        SHAPE_VHS_CIRCLE,
        SHAPE_OKHSL_CIRCLE,
        SHAPE_OK_HS_RECTANGLE,
        SHAPE_OK_HL_RECTANGLE,
    ];
    let mut pickers = Vec::new();
    for (i, shape) in shapes.into_iter().enumerate() {
        let p = spawn(w, "color_picker", Some(root)).unwrap();
        let cp = w.get_mut::<UiColorPicker>(p).unwrap();
        (cp.shape, cp.mode, cp.color) = (shape, i as u8 % 4, [0.0, 0.0, 0.0, 1.0]);
        pickers.push(p);
    }
    w.get_mut::<UiColorPicker>(pickers[0]).unwrap().color = [2.0, 0.0, 0.0, 1.0];
    add_preset(w, pickers[1], [1.0, 0.0, 0.0, 1.0]).unwrap();
    add_recent_preset(w, pickers[1], [0.0, 1.0, 0.0, 1.0]).unwrap();
    spawn(w, "color_picker_button", Some(root)).unwrap();

    let g = spawn(w, "graph_edit", Some(root)).unwrap();
    set_size(w, g, [800.0, 600.0], false).unwrap();
    set_graph_type_name(w, g, 1, "Number").unwrap();
    let mut nodes = Vec::new();
    for (title, x) in [("Adder", 0.0), ("Multiplier", 300.0)] {
        let n = spawn(w, "graph_node", Some(g)).unwrap();
        text::set_text(w, n, title);
        w.get_mut::<UiGraphElement>(n).unwrap().position_offset = [x, 0.0];
        let body = spawn(w, "label", Some(n)).unwrap();
        text::set_text(w, body, "slot body");
        let slot = GraphSlot {
            enable_left: true,
            type_left: 1,
            enable_right: true,
            type_right: 1,
            ..GraphSlot::default()
        };
        set_graph_slot(w, n, 0, slot).unwrap();
        nodes.push(n);
    }

    let b = spawn(w, "menu_button", Some(root)).unwrap();
    let m = widgets::menu_button::button_popup(w, b).unwrap();
    let item = widgets::menu::add_item(w, m, "Store game", 1).unwrap();
    let accel = w.intern("ctrl+shift+alt+meta+s").0;
    w.get_mut::<widgets::menu::UiMenuItem>(item).unwrap().accel = accel;

    let bar = spawn(w, "progress_bar", Some(root)).unwrap();
    set_value(w, bar, 50.0).unwrap();
    for (playing, paused) in [(false, false), (true, false), (true, true)] {
        let v = spawn(w, "video_player", Some(root)).unwrap();
        let p = w.get_mut::<widgets::video::UiVideo>(v).unwrap();
        (p.playing, p.paused) = (playing, paused);
    }
    ui.step();
    connect_graph_nodes(ui.registry(), g, nodes[0], 0, nodes[1], 0, false).unwrap();
    // A graph node takes the focus, which its selected slot needs, for a reader.
    luna_platform_module::services(ui.registry())
        .unwrap()
        .activate_a11y();
    ui.input(vec![]);
    grab_focus(ui.registry(), nodes[0]).unwrap();
    ui.get_mut::<UiGraphNode>(nodes[0]).selected_slot = 0;
    let x = ui.get::<UiColorPickerParts>(pickers[1]);
    for t in [x.presets_toggle, x.recent_toggle] {
        widgets::button::press(ui.registry(), t.unwrap()).unwrap();
    }
    // A folder selected where a file or a folder opens; saving over a file asks first.
    for f in dialogs {
        let mode = ui.get::<UiFileDialog>(f).file_mode;
        if mode == FILE_MODE_OPEN_ANY {
            let files = ui.get::<UiFileDialogParts>(f).files.unwrap();
            let first = widgets::item_list::list_items(ui.registry(), files)[0];
            widgets::item_list::select_item(ui.registry(), files, first, true).unwrap();
        }
        if mode == FILE_MODE_SAVE_FILE {
            set_current_file(ui.registry(), f, "a.txt").unwrap();
            let ok = dialog_ok_button(ui.registry(), f).unwrap();
            widgets::button::press(ui.registry(), ok).unwrap();
        }
    }
    ui.step();
    ui.step();
    ui
}

/// The entities holding `T`.
fn all_of<T: luna_ecs::Component>(ui: &mut UiTestApp) -> Vec<Entity> {
    let mut out = Vec::new();
    let w = ui.registry();
    w.register::<T>();
    w.query::<(Entity, &T)>().for_each(w, |(e, _)| out.push(e));
    out
}

/// Everything the UI shows or tells a reader: each node's shown text, and for each node of the
/// reader's tree its name, description, value, tooltip, placeholder and actions.
fn everything_said(ui: &mut UiTestApp) -> Vec<String> {
    let mut out = Vec::new();
    for e in all_of::<UiNode>(ui) {
        out.push(text::shown(ui.registry(), e));
    }
    let tree = ui.a11y_tree();
    for n in tree.nodes.values() {
        let texts = [
            n.label(),
            n.description(),
            n.value(),
            n.tooltip(),
            n.placeholder(),
        ];
        out.extend(texts.into_iter().flatten().map(String::from));
        out.extend(n.custom_actions().iter().map(|a| a.description.to_string()));
    }
    out.retain(|s| !s.is_empty());
    out.sort();
    out.dedup();
    out
}

#[test]
fn no_built_in_english_shows_or_is_announced_in_chinese() {
    let dir = folder("chinese");
    let english = table("en");
    let chinese = table("zh-CN");
    let differs = |(id, m): &(String, serde_json::Map<String, serde_json::Value>)| {
        let zh = chinese
            .iter()
            .find(|(z, _)| z == id)
            .map(|(_, z)| &z["text"]);
        (zh != Some(&m["text"])).then(|| m["text"].as_str().unwrap().to_string())
    };
    let words: Vec<String> = english.iter().filter_map(differs).collect();
    let mut ui = every_widget("zh-CN", &dir);
    let said = everything_said(&mut ui);
    let english_said: Vec<&String> = said.iter().filter(|s| words.contains(s)).collect();
    assert!(
        english_said.is_empty(),
        "shown or announced in English: {english_said:?}"
    );
    for chinese in [
        "确定",
        "保存文件",
        "刷新文件列表。",
        "全选",
        "Ctrl+Shift+Alt+Meta+S",
        "色相",
        "缩小",
        "已停止",
        "50%",
    ] {
        assert!(
            said.iter().any(|s| s == chinese),
            "{chinese} is said: {said:?}"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn en_xa_reaches_every_built_in_string() {
    let dir = folder("pseudo");
    // In English the sweep says every message, so it reaches every site.
    let mut ui = every_widget("en", &dir);
    let said = everything_said(&mut ui);
    let unsaid: Vec<String> = table("en")
        .into_iter()
        .filter(|(id, _)| id != "ui.key.command" || luna_platform::command_is_meta())
        .filter_map(|(id, m)| {
            let text = m["text"].as_str().unwrap();
            let pieces = text
                .split(['{', '}'])
                .step_by(2)
                .flat_map(|p| p.split('\n'));
            let longest = pieces.max_by_key(|p| p.len()).unwrap_or("");
            (!said.iter().any(|s| s.contains(longest))).then_some(id)
        })
        .collect();
    assert!(unsaid.is_empty(), "no site says {unsaid:?}");
    drop(ui);

    let mut ui = every_widget("en-XA", &dir);
    let said = everything_said(&mut ui);
    let unaccented: Vec<&String> = said
        .iter()
        .filter(|s| s.chars().any(|c| c.is_ascii_alphabetic()))
        .filter(|s| !s.starts_with('«') && !s.starts_with(&dir) && !OURS.contains(&s.as_str()))
        .collect();
    assert!(
        unaccented.is_empty(),
        "built-in text outside the tables: {unaccented:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_reader_hears_the_built_in_words_of_the_new_language_after_a_switch() {
    let dir = folder("reader");
    let mut ui = ui_in("en");
    let d = spawn(ui.registry(), "file_dialog", None).unwrap();
    set_current_dir(ui.registry(), d, &dir).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    let services = luna_platform_module::services(ui.registry()).unwrap();
    services.activate_a11y();
    ui.input(vec![]);
    let mut mirror = a11y::A11yTree::default();
    for u in services.take_a11y_updates() {
        mirror.apply(u);
    }
    let files = ui.get::<UiFileDialogParts>(d).files.unwrap();
    let sub = widgets::item_list::list_items(ui.registry(), files)[0];
    assert_eq!(mirror.node(sub).description(), Some("folder"));

    switch(&mut ui, "zh-CN");
    for u in services.take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror.node(d).label(), Some("保存文件"));
    assert_eq!(mirror.node(sub).description(), Some("文件夹"));
    assert_eq!(
        mirror,
        ui.a11y_tree(),
        "the reader holds what the UI says now"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// The UI harness with `luna.i18n` over a project whose English table names a stopped video
/// player's state `word`, read again every millisecond; a video player and a label under the
/// screen root, and a reader's copy of the tree. Returns the harness, the project's root, the
/// player and the reader's copy.
fn reader_over_a_table(word: &str) -> (UiTestApp, std::path::PathBuf, Entity, a11y::A11yTree) {
    let root = std::env::temp_dir().join(format!("luna-strings-{word}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("strings")).unwrap();
    write_table(&root, word);
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut ui = UiTestApp::new();
    ui.app.add_module(I18nModule::default()).unwrap();
    ui.app.add_module(luna_scene::SceneModule).unwrap();
    let assets = luna_scene::AssetsModule::new(root.to_str().unwrap());
    ui.app.add_module(assets).unwrap();
    // Set before the first frame, whose watch would otherwise wait the default interval.
    let s = ui.app.registry.find_singleton(luna_scene::ASSETS).unwrap();
    ui.get_mut::<luna_scene::AssetSettings>(s).watch_ms = 1;
    let screen = ui.root;
    let video = ui.spawn("video_player", screen);
    let label = ui.spawn("label", screen);
    text::set_text(ui.registry(), label, "Credits");
    ui.step();
    let services = luna_platform_module::services(ui.registry()).unwrap();
    services.activate_a11y();
    ui.input(vec![]);
    let mut mirror = a11y::A11yTree::default();
    for u in services.take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror.node(video).value(), Some(word));
    (ui, root, video, mirror)
}

fn write_table(root: &std::path::Path, word: &str) {
    let table = format!("[ui.a11y.video.stopped]\ntext = \"{word}\"\n");
    std::fs::write(root.join("strings/en.strings.toml"), table).unwrap();
}

/// Two frames after the watch's interval.
fn two_frames(ui: &mut UiTestApp) {
    std::thread::sleep(std::time::Duration::from_millis(5));
    ui.step();
    ui.step();
}

#[test]
fn a_reader_hears_the_words_of_a_table_replaced_while_the_language_stays() {
    let (mut ui, root, video, mut mirror) = reader_over_a_table("stopped");
    let services = luna_platform_module::services(ui.registry()).unwrap();
    write_table(&root, "halted");
    two_frames(&mut ui);
    let updates = services.take_a11y_updates();
    let sent: Vec<a11y::accesskit::NodeId> = updates
        .iter()
        .flat_map(|u| u.nodes.iter().map(|n| n.0))
        .collect();
    assert_eq!(
        sent,
        [a11y::node_id(video)],
        "only the node whose words changed"
    );
    for u in updates {
        mirror.apply(u);
    }
    assert_eq!(mirror.node(video).value(), Some("halted"));
    assert_eq!(
        mirror,
        ui.a11y_tree(),
        "the reader holds what the UI says now"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_reader_is_sent_nothing_without_a_table_change_or_a_switch() {
    let (mut ui, root, _, _) = reader_over_a_table("still");
    let services = luna_platform_module::services(ui.registry()).unwrap();
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        ui.step();
        let stats = ui.app.invoke("ui.stats", serde_json::json!({})).unwrap();
        assert_eq!(
            stats["a11y"]["described"], 0,
            "an unchanged frame describes no node again: {stats:#}"
        );
    }
    assert!(
        services.take_a11y_updates().is_empty(),
        "an unchanged frame sends nothing"
    );
    std::fs::remove_dir_all(root).unwrap();
}
