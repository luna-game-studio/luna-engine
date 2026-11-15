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

/// Each message of luna-ui's table in `language`: its id and its fields, from the JSON the
/// module hands `luna.i18n`.
fn table(language: &str) -> Vec<(String, serde_json::Map<String, serde_json::Value>)> {
    let name = format!("strings/{language}.strings.toml");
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
        if fields.get("text").is_some_and(|t| t.is_string()) {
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
        .filter(|l| l.language == "zh-Hans")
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
}

#[test]
fn dialog_buttons_say_ok_and_cancel_in_the_active_language() {
    let mut ui = ui_in("zh-Hans");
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
    switch(&mut ui, "zh-Hans");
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
    switch(&mut ui, "zh-Hans");
    assert_eq!(said(&mut ui), both("保存文件", "刷新文件。"));
    ui.get_mut::<UiFileDialog>(d).file_mode = FILE_MODE_OPEN_FILE;
    ui.step();
    assert_eq!(said(&mut ui), both("打开文件", "刷新文件。"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_native_file_dialog_is_given_the_resolved_title() {
    let dir = folder("native");
    let mut ui = ui_in("zh-Hans");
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
