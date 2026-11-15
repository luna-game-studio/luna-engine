//! File dialogs on a temp folder: listing, filters, sorting, modes and their results, save
//! validation, history, favourites and recents, options, shortcuts and the native dialog.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A fresh folder under the temp folder holding `files` (a name ending in `/` is a folder).
fn temp(name: &str, files: &[&str]) -> String {
    let dir = std::env::temp_dir().join(format!("luna-file-dialog-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in files {
        let path = dir.join(f);
        if f.ends_with('/') {
            std::fs::create_dir_all(path).unwrap();
        } else {
            std::fs::write(path, f.as_bytes()).unwrap();
        }
    }
    dir.to_str().unwrap().to_string()
}

/// A shown file dialog of `mode` in folder `dir`; the events so far are dropped.
fn shown(mode: u8, dir: &str) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    ui.step();
    let d = spawn(ui.registry(), "file_dialog", None).unwrap();
    ui.get_mut::<UiFileDialog>(d).file_mode = mode;
    set_current_dir(ui.registry(), d, dir).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    ui.events();
    (ui, d)
}

fn parts(ui: &UiTestApp, d: Entity) -> UiFileDialogParts {
    ui.get::<UiFileDialogParts>(d)
}

fn text_of(ui: &mut UiTestApp, e: Entity) -> String {
    text::shown(ui.registry(), e)
}

/// The names the file list shows, in order.
fn listed(ui: &mut UiTestApp, d: Entity) -> Vec<String> {
    let files = parts(ui, d).files.unwrap();
    let items = list_items(ui.registry(), files);
    items.into_iter().map(|i| text_of(ui, i)).collect()
}

#[test]
fn the_list_shows_folders_first_then_files_by_name_without_hidden_ones() {
    let dir = temp(
        "list",
        &["b.txt", "A.txt", "c/", ".hidden", "a/", "10.txt", "9.txt"],
    );
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    assert_eq!(
        listed(&mut ui, d),
        ["a", "c", "9.txt", "10.txt", "A.txt", "b.txt"]
    );
    ui.get_mut::<UiFileDialog>(d).show_hidden = true;
    ui.step();
    assert_eq!(listed(&mut ui, d)[2], ".hidden");
    std::fs::remove_dir_all(dir).unwrap();
}

/// The results the dialog emitted, as (kind, payload), in order; other events are dropped.
fn results(ui: &mut UiTestApp, d: Entity) -> Vec<(String, String)> {
    let kinds = [
        "file_selected",
        "files_selected",
        "dir_selected",
        "canceled",
        "filename_filter_changed",
    ];
    let mut out = Vec::new();
    for (ev, payload) in ui.events() {
        let kind = ui.kind_name(ev.kind);
        if ev.source == Some(d) && kinds.contains(&kind.as_str()) {
            out.push((kind, String::from_utf8(payload.to_vec()).unwrap()));
        }
    }
    out
}

fn result(kind: &str, payload: &str) -> Vec<(String, String)> {
    vec![(kind.to_string(), payload.to_string())]
}

/// The centre of node `e` in the screen's logical units.
fn centre(ui: &UiTestApp, e: Entity) -> [f32; 2] {
    let x = ui.get::<UiGlobal>(e).xform;
    let s = ui.size(e);
    [x[4] + s[0] / 2.0, x[5] + s[1] / 2.0]
}

/// The file list item showing `name`.
fn item(ui: &mut UiTestApp, d: Entity, name: &str) -> Entity {
    let files = parts(ui, d).files.unwrap();
    let items = list_items(ui.registry(), files);
    items
        .into_iter()
        .find(|&i| text_of(ui, i) == name)
        .unwrap_or_else(|| panic!("no item {name}"))
}

/// Clicks the file list item showing `name`.
fn click_item(ui: &mut UiTestApp, d: Entity, name: &str) {
    let it = item(ui, d, name);
    let at = centre(ui, it);
    ui.click(at);
    ui.step();
}

/// Double-clicks the file list item showing `name`.
fn activate(ui: &mut UiTestApp, d: Entity, name: &str) {
    let it = item(ui, d, name);
    let at = centre(ui, it);
    ui.click(at);
    ui.click(at);
    ui.step();
}

fn press(ui: &mut UiTestApp, b: Option<Entity>) {
    widgets::button::press(ui.registry(), b.unwrap()).unwrap();
    ui.step();
}

fn ok(ui: &mut UiTestApp, d: Entity) -> Entity {
    dialog_ok_button(ui.registry(), d).unwrap()
}

fn confirm(ui: &mut UiTestApp, d: Entity) {
    let b = ok(ui, d);
    press(ui, Some(b));
}

fn ok_state(ui: &mut UiTestApp, d: Entity) -> (String, bool) {
    let b = ok(ui, d);
    (
        text_of(ui, b),
        ui.get::<widgets::button::UiPressable>(b).disabled,
    )
}

fn pressed(ui: &UiTestApp, b: Option<Entity>) -> bool {
    ui.get::<widgets::button::UiPressable>(b.unwrap()).pressed
}

fn disabled(ui: &UiTestApp, b: Option<Entity>) -> bool {
    ui.get::<widgets::button::UiPressable>(b.unwrap()).disabled
}

fn path(dir: &str, name: &str) -> String {
    std::path::Path::new(dir)
        .join(name)
        .to_str()
        .unwrap()
        .to_string()
}

fn visible(ui: &UiTestApp, e: Option<Entity>) -> bool {
    ui.get::<UiCanvas>(e.unwrap()).visible
}

fn texts(ui: &mut UiTestApp, items: Vec<Entity>) -> Vec<String> {
    items.into_iter().map(|i| text_of(ui, i)).collect()
}

#[test]
fn filters_fill_the_filter_button_and_narrow_the_list() {
    let dir = temp("filters", &["a.png", "b.jpg", "c.txt", "d.md", "sub/"]);
    let mut ui = UiTestApp::new();
    ui.step();
    let d = spawn(ui.registry(), "file_dialog", None).unwrap();
    assert!(add_filter(ui.registry(), d, ".png", "").is_err());
    add_filter(ui.registry(), d, "*.png, *.jpg", "Images").unwrap();
    add_filter(ui.registry(), d, "*.txt", "").unwrap();
    set_current_dir(ui.registry(), d, &dir).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    let filter = parts(&ui, d).filter.unwrap();
    let items = widgets::menu_button::option_items(ui.registry(), filter);
    assert_eq!(
        texts(&mut ui, items),
        [
            "All Recognized (*.png, *.jpg, *.txt)",
            "Images (*.png, *.jpg)",
            "(*.txt)",
            "All Files (*.*)"
        ]
    );
    assert_eq!(listed(&mut ui, d), ["sub", "a.png", "b.jpg", "c.txt"]);
    widgets::menu_button::option_select(ui.registry(), filter, 2).unwrap();
    ui.step();
    assert_eq!(listed(&mut ui, d), ["sub", "c.txt"]);
    widgets::menu_button::option_select(ui.registry(), filter, 3).unwrap();
    ui.step();
    assert_eq!(
        listed(&mut ui, d),
        ["sub", "a.png", "b.jpg", "c.txt", "d.md"]
    );
    ui.events();
    ui.get_mut::<UiFileDialog>(d).show_filename_filter = true;
    set_filename_filter(ui.registry(), d, "J").unwrap();
    ui.step();
    assert_eq!(listed(&mut ui, d), ["b.jpg"], "names holding the filter");
    assert_eq!(results(&mut ui, d), result("filename_filter_changed", "J"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn picking_a_filter_rewrites_the_extension_of_the_file_name() {
    let dir = temp("rename", &[]);
    let mut ui = UiTestApp::new();
    ui.step();
    let d = spawn(ui.registry(), "file_dialog", None).unwrap();
    add_filter(ui.registry(), d, "*.png", "Images").unwrap();
    add_filter(ui.registry(), d, "*.JPG", "Photos").unwrap();
    set_current_dir(ui.registry(), d, &dir).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    set_current_file(ui.registry(), d, "shot.png").unwrap();
    ui.step();
    let filter = parts(&ui, d).filter.unwrap();
    let menu = widgets::menu_button::button_popup(ui.registry(), filter).unwrap();
    widgets::menu::activate_item(ui.registry(), menu, 2, events::CAUSE_API).unwrap();
    ui.step();
    assert_eq!(current_file(ui.registry(), d), "shot.jpg");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_sort_menu_orders_by_name_type_and_time_either_way() {
    let dir = temp("sort", &["b.txt", "a.zip", "c.md", "x/", "y/"]);
    for (i, f) in ["c.md", "a.zip", "b.txt"].iter().enumerate() {
        let file = std::fs::File::options()
            .write(true)
            .open(path(&dir, f))
            .unwrap();
        let t = std::time::Duration::from_secs(1_000_000 + i as u64 * 100);
        file.set_modified(std::time::UNIX_EPOCH + t).unwrap();
    }
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    let sort = parts(&ui, d).sort.unwrap();
    let menu = widgets::menu_button::button_popup(ui.registry(), sort).unwrap();
    let pick = |ui: &mut UiTestApp, x: usize| {
        widgets::menu::activate_item(ui.registry(), menu, x, events::CAUSE_API).unwrap();
        ui.step();
        listed(ui, d)
    };
    assert_eq!(pick(&mut ui, 1), ["y", "x", "c.md", "b.txt", "a.zip"]);
    assert_eq!(ui.get::<UiFileDialog>(d).sort, SORT_NAME_REVERSE);
    assert_eq!(pick(&mut ui, 2), ["x", "y", "c.md", "b.txt", "a.zip"]);
    assert_eq!(pick(&mut ui, 3), ["x", "y", "a.zip", "b.txt", "c.md"]);
    assert_eq!(
        pick(&mut ui, 4)[2..],
        ["b.txt", "a.zip", "c.md"],
        "newest first"
    );
    assert_eq!(pick(&mut ui, 5)[2..], ["c.md", "a.zip", "b.txt"]);
    let items = widgets::menu::menu_items(ui.registry(), menu);
    let checked: Vec<bool> = items
        .into_iter()
        .map(|i| ui.get::<widgets::menu::UiMenuItem>(i).checked)
        .collect();
    assert_eq!(checked, [false, false, false, false, false, true]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn open_file_picks_an_existing_file_and_hides_first() {
    let dir = temp("open", &["a.txt", "b.txt", "sub/"]);
    let (mut ui, d) = shown(FILE_MODE_OPEN_FILE, &dir);
    let first = item(&mut ui, d, "sub");
    assert!(
        ui.get::<UiListItem>(first).selected,
        "the first item is picked"
    );
    assert_eq!(current_file(ui.registry(), d), "");
    assert_eq!(ok_state(&mut ui, d), ("Open".to_string(), true), "a folder");
    click_item(&mut ui, d, "a.txt");
    assert_eq!(current_file(ui.registry(), d), "a.txt");
    assert_eq!(ok_state(&mut ui, d), ("Open".to_string(), false));
    click_item(&mut ui, d, "b.txt");
    assert_eq!(current_file(ui.registry(), d), "b.txt");
    ui.events();
    confirm(&mut ui, d);
    assert!(!visible(&ui, Some(d)));
    assert_eq!(
        results(&mut ui, d),
        result("file_selected", &path(&dir, "b.txt"))
    );
    assert_eq!(recent_dirs(ui.registry()), [format!("{dir}/")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn activating_a_folder_opens_it_and_activating_a_file_picks_it() {
    let dir = temp("activate", &["sub/", "sub/inner.txt", "top.txt"]);
    let (mut ui, d) = shown(FILE_MODE_OPEN_FILE, &dir);
    activate(&mut ui, d, "sub");
    assert_eq!(current_dir(ui.registry(), d), path(&dir, "sub"));
    assert_eq!(listed(&mut ui, d), ["inner.txt"]);
    let field = parts(&ui, d).path.unwrap();
    assert_eq!(text_of(&mut ui, field), path(&dir, "sub"));
    ui.events();
    activate(&mut ui, d, "inner.txt");
    assert_eq!(
        results(&mut ui, d),
        result("file_selected", &path(&dir, "sub/inner.txt"))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn open_files_picks_every_selected_file() {
    let dir = temp("multi", &["a.txt", "b.txt", "c.txt"]);
    let (mut ui, d) = shown(FILE_MODE_OPEN_FILES, &dir);
    let files = parts(&ui, d).files.unwrap();
    assert_eq!(ui.get::<UiItemList>(files).select_mode, LIST_SELECT_MULTI);
    let c = item(&mut ui, d, "c.txt");
    select_item(ui.registry(), files, c, false).unwrap();
    ui.step();
    ui.events();
    confirm(&mut ui, d);
    let want = [path(&dir, "a.txt"), path(&dir, "c.txt")].join("\n");
    assert_eq!(results(&mut ui, d), result("files_selected", &want));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn open_dir_lists_files_disabled_and_picks_the_folder_or_its_selected_child() {
    let dir = temp("opendir", &["sub/", "file.txt"]);
    let (mut ui, d) = shown(FILE_MODE_OPEN_DIR, &dir);
    let f = item(&mut ui, d, "file.txt");
    assert!(ui.get::<UiListItem>(f).disabled);
    assert!(!visible(&ui, parts(&ui, d).file_row), "no file name row");
    let current = ("Select Current Folder".to_string(), false);
    assert_eq!(ok_state(&mut ui, d), current);
    click_item(&mut ui, d, "sub");
    let this = ("Select This Folder".to_string(), false);
    assert_eq!(ok_state(&mut ui, d), this);
    ui.events();
    confirm(&mut ui, d);
    assert_eq!(
        results(&mut ui, d),
        result("dir_selected", &path(&dir, "sub"))
    );
    let (mut ui, d) = shown(FILE_MODE_OPEN_DIR, &dir);
    confirm(&mut ui, d);
    assert_eq!(results(&mut ui, d), result("dir_selected", &dir));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn open_any_picks_a_file_or_else_the_folder() {
    let dir = temp("any", &["sub/", "a.txt"]);
    let (mut ui, d) = shown(FILE_MODE_OPEN_ANY, &dir);
    let this = ("Select This Folder".to_string(), false);
    assert_eq!(ok_state(&mut ui, d), this, "the first item, a folder");
    confirm(&mut ui, d);
    assert_eq!(
        results(&mut ui, d),
        result("dir_selected", &path(&dir, "sub"))
    );
    let (mut ui, d) = shown(FILE_MODE_OPEN_ANY, &dir);
    click_item(&mut ui, d, "a.txt");
    ui.events();
    confirm(&mut ui, d);
    assert_eq!(
        results(&mut ui, d),
        result("file_selected", &path(&dir, "a.txt"))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn saving_appends_the_filters_extension_and_refuses_an_empty_name() {
    let dir = temp("save", &[]);
    let mut ui = UiTestApp::new();
    ui.step();
    let d = spawn(ui.registry(), "file_dialog", None).unwrap();
    add_filter(ui.registry(), d, "*.png", "Images").unwrap();
    set_current_dir(ui.registry(), d, &dir).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    assert_eq!(ok_state(&mut ui, d), ("Save".to_string(), false));
    let invalid = parts(&ui, d).invalid;
    confirm(&mut ui, d);
    assert!(visible(&ui, invalid), "an empty name is refused");
    assert!(visible(&ui, Some(d)));
    hide_window(ui.registry(), invalid.unwrap()).unwrap();
    set_current_file(ui.registry(), d, "shot").unwrap();
    ui.step();
    ui.events();
    confirm(&mut ui, d);
    assert_eq!(
        results(&mut ui, d),
        result("file_selected", &path(&dir, "shot.png"))
    );
    assert_eq!(current_file(ui.registry(), d), "shot.png");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn saving_over_a_file_asks_first_unless_the_warning_is_off() {
    let dir = temp("overwrite", &["old.txt"]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    set_current_file(ui.registry(), d, "old.txt").unwrap();
    ui.step();
    ui.events();
    confirm(&mut ui, d);
    let ask = parts(&ui, d).confirm_save.unwrap();
    assert!(visible(&ui, Some(ask)));
    assert_eq!(results(&mut ui, d), []);
    let target = path(&dir, "old.txt");
    assert_eq!(
        text_of(&mut ui, ask),
        format!("File \"{target}\" already exists.\nDo you want to overwrite it?")
    );
    confirm(&mut ui, ask);
    assert!(!visible(&ui, Some(d)));
    assert_eq!(results(&mut ui, d), result("file_selected", &target));
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    ui.get_mut::<UiFileDialog>(d).customization &= !CUSTOMIZE_OVERWRITE_WARNING;
    set_current_file(ui.registry(), d, "old.txt").unwrap();
    ui.step();
    confirm(&mut ui, d);
    assert_eq!(results(&mut ui, d), result("file_selected", &target));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cancel_clears_the_file_name() {
    let dir = temp("cancel", &[]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    set_current_file(ui.registry(), d, "draft.txt").unwrap();
    ui.step();
    let cancel = dialog_cancel_button(ui.registry(), d);
    press(&mut ui, cancel);
    ui.step();
    assert!(!visible(&ui, Some(d)));
    assert_eq!(current_file(ui.registry(), d), "");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn back_forward_and_up_walk_the_history() {
    let dir = temp("history", &["a/", "a/b/"]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    let p = parts(&ui, d);
    assert!(disabled(&ui, p.back) && disabled(&ui, p.forward));
    activate(&mut ui, d, "a");
    activate(&mut ui, d, "b");
    assert_eq!(current_dir(ui.registry(), d), path(&dir, "a/b"));
    assert!(!disabled(&ui, p.back) && disabled(&ui, p.forward));
    press(&mut ui, p.back);
    assert_eq!(current_dir(ui.registry(), d), path(&dir, "a"));
    press(&mut ui, p.back);
    assert_eq!(current_dir(ui.registry(), d), dir);
    assert!(disabled(&ui, p.back) && !disabled(&ui, p.forward));
    press(&mut ui, p.forward);
    assert_eq!(current_dir(ui.registry(), d), path(&dir, "a"));
    press(&mut ui, p.up);
    assert_eq!(current_dir(ui.registry(), d), dir);
    assert!(disabled(&ui, p.forward), "a new step drops the steps ahead");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_path_field_opens_what_is_typed_and_a_missing_folder_is_refused() {
    let dir = temp("pathfield", &["sub/"]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    let field = parts(&ui, d).path.unwrap();
    let at = centre(&ui, field);
    ui.click(at);
    ui.step();
    widgets::line_edit::select_all(ui.registry(), field);
    ui.text("sub");
    ui.key("Enter", true);
    ui.step();
    assert_eq!(current_dir(ui.registry(), d), path(&dir, "sub"));
    assert!(set_current_dir(ui.registry(), d, "missing").is_err());
    assert_eq!(current_dir(ui.registry(), d), path(&dir, "sub"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_root_keeps_the_dialog_inside_it() {
    let dir = temp("root", &["inside/", "inside/deep/"]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    set_root(ui.registry(), d, "inside").unwrap();
    ui.step();
    assert_eq!(current_dir(ui.registry(), d), path(&dir, "inside"));
    let p = parts(&ui, d);
    assert_eq!(
        text_of(&mut ui, p.path.unwrap()),
        "",
        "shown under the root"
    );
    activate(&mut ui, d, "deep");
    assert_eq!(text_of(&mut ui, p.path.unwrap()), "deep");
    press(&mut ui, p.up);
    press(&mut ui, p.up);
    assert_eq!(
        current_dir(ui.registry(), d),
        path(&dir, "inside"),
        "up stops"
    );
    assert!(set_current_dir(ui.registry(), d, &dir).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn favourites_toggle_list_and_open_folders() {
    let dir = temp("favorites", &["fav/"]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    let p = parts(&ui, d);
    activate(&mut ui, d, "fav");
    press(&mut ui, p.favorite);
    let fav = format!("{}/", path(&dir, "fav"));
    assert_eq!(favorite_dirs(ui.registry()), [fav]);
    assert!(pressed(&ui, p.favorite));
    let favs = list_items(ui.registry(), p.favorites.unwrap());
    assert_eq!(texts(&mut ui, favs.clone()), ["fav"]);
    assert!(
        ui.get::<UiListItem>(favs[0]).selected,
        "the current one is lit"
    );
    press(&mut ui, p.up);
    assert!(!pressed(&ui, p.favorite));
    let favs = list_items(ui.registry(), p.favorites.unwrap());
    let at = centre(&ui, favs[0]);
    ui.click(at);
    ui.step();
    assert_eq!(current_dir(ui.registry(), d), path(&dir, "fav"));
    press(&mut ui, p.favorite);
    assert_eq!(favorite_dirs(ui.registry()), Vec::<String>::new());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn recent_folders_come_first_once_and_missing_ones_are_dropped() {
    let dir = temp("recents", &["a/", "b/"]);
    let (mut ui, d) = shown(FILE_MODE_OPEN_DIR, &dir);
    let a = format!("{}/", path(&dir, "a"));
    let gone = format!("{}/", path(&dir, "gone"));
    set_recent_dirs(ui.registry(), &[a.clone(), gone]);
    set_current_dir(ui.registry(), d, "a").unwrap();
    ui.step();
    confirm(&mut ui, d);
    assert_eq!(recent_dirs(ui.registry()), std::slice::from_ref(&a));
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    set_current_dir(ui.registry(), d, "../b").unwrap();
    ui.step();
    confirm(&mut ui, d);
    let b = format!("{}/", path(&dir, "b"));
    assert_eq!(recent_dirs(ui.registry()), [b, a]);
    let list = parts(&ui, d).recents.unwrap();
    let recents = list_items(ui.registry(), list);
    assert_eq!(texts(&mut ui, recents), ["b", "a"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn options_are_check_boxes_and_option_buttons_read_back_by_name() {
    let dir = temp("options", &[]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    let check = add_file_option(ui.registry(), d, "Compress", &[], 5).unwrap();
    let pick = add_file_option(ui.registry(), d, "Format", &["png", "jpg"], 7).unwrap();
    ui.step();
    let named = |n: &str, v| (n.to_string(), v);
    assert_eq!(
        selected_file_options(ui.registry(), d),
        [named("Compress", 1), named("Format", 1)],
        "defaults are clamped"
    );
    widgets::button::set_pressed(ui.registry(), check, false);
    widgets::menu_button::option_select(ui.registry(), pick, 0).unwrap();
    assert_eq!(
        selected_file_options(ui.registry(), d),
        [named("Compress", 0), named("Format", 0)]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_new_folder_is_made_and_opened_and_a_failure_is_reported() {
    let dir = temp("mkdir", &["taken/"]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    let p = parts(&ui, d);
    assert!(visible(&ui, p.new_folder));
    press(&mut ui, p.new_folder);
    assert!(visible(&ui, p.make_dir));
    text::set_text(ui.registry(), p.make_dir_name.unwrap(), "made");
    ui.step();
    confirm(&mut ui, p.make_dir.unwrap());
    assert_eq!(current_dir(ui.registry(), d), path(&dir, "made"));
    assert!(std::path::Path::new(&path(&dir, "made")).is_dir());
    press(&mut ui, p.up);
    press(&mut ui, p.new_folder);
    text::set_text(ui.registry(), p.make_dir_name.unwrap(), "taken");
    ui.step();
    confirm(&mut ui, p.make_dir.unwrap());
    assert!(visible(&ui, p.make_dir_error));
    let (ui, d) = shown(FILE_MODE_OPEN_FILE, &dir);
    assert!(
        !visible(&ui, parts(&ui, d).new_folder),
        "none when opening files"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn customization_hides_the_tools() {
    let dir = temp("custom", &[]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    let p = parts(&ui, d);
    let off = CUSTOMIZE_FAVORITES | CUSTOMIZE_FILE_SORT;
    ui.get_mut::<UiFileDialog>(d).customization = CUSTOMIZE_ALL & !off;
    ui.step();
    assert!(!visible(&ui, p.favorite) && !visible(&ui, p.favorites_box));
    assert!(!visible(&ui, p.sort));
    assert!(visible(&ui, p.hidden) && visible(&ui, p.recents_box));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn display_modes_lay_the_files_out_as_thumbnails_or_a_list() {
    let dir = temp("display", &["a.txt"]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    let p = parts(&ui, d);
    let files = p.files.unwrap();
    let l = ui.get::<UiItemList>(files);
    let shape = (l.icon_mode, l.max_columns, l.fixed_column_width);
    assert_eq!(shape, (ICON_MODE_TOP, 0, 96));
    assert_eq!(l.fixed_icon_size, [64, 64]);
    assert!(pressed(&ui, p.thumbnails));
    let at = centre(&ui, p.list.unwrap());
    ui.click(at);
    ui.step();
    assert_eq!(ui.get::<UiFileDialog>(d).display_mode, DISPLAY_LIST);
    let l = ui.get::<UiItemList>(files);
    let shape = (l.icon_mode, l.max_columns, l.max_text_lines);
    assert_eq!(shape, (ICON_MODE_LEFT, 1, 1));
    assert!(pressed(&ui, p.list) && !pressed(&ui, p.thumbnails));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn shortcuts_go_up_refresh_find_and_focus_the_path() {
    let dir = temp("keys", &["sub/"]);
    let (mut ui, d) = shown(FILE_MODE_OPEN_FILE, &dir);
    activate(&mut ui, d, "sub");
    ui.key("Backspace", true);
    ui.step();
    assert_eq!(current_dir(ui.registry(), d), dir);
    std::fs::write(path(&dir, "new.txt"), "n").unwrap();
    ui.step();
    assert_eq!(listed(&mut ui, d), ["sub"], "kept until refreshed");
    ui.key("F5", true);
    ui.step();
    assert_eq!(listed(&mut ui, d), ["sub", "new.txt"]);
    ui.key("cmd+f", true);
    ui.step();
    assert!(ui.get::<UiFileDialog>(d).show_filename_filter);
    assert!(visible(&ui, parts(&ui, d).filename_filter_row));
    ui.key("cmd+l", true);
    ui.step();
    let field = parts(&ui, d).path.unwrap();
    assert_eq!(focus_owner(ui.registry(), d), Some(field));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_native_dialog_replaces_the_window_and_its_answer_is_the_result() {
    let dir = temp("native", &["a.txt"]);
    let mut ui = UiTestApp::new();
    ui.step();
    let d = spawn(ui.registry(), "file_dialog", None).unwrap();
    ui.get_mut::<UiFileDialog>(d).file_mode = FILE_MODE_OPEN_FILE;
    ui.get_mut::<UiFileDialog>(d).use_native = true;
    add_filter(ui.registry(), d, "*.txt", "Text").unwrap();
    set_current_dir(ui.registry(), d, &dir).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    assert!(!visible(&ui, Some(d)) && !is_shown(ui.registry(), d));
    let services = luna_platform_module::services(ui.registry()).unwrap();
    let request = services.file_dialog().unwrap();
    assert_eq!((request.title.as_str(), request.mode), ("Open a File", 0));
    assert_eq!(request.dir, dir);
    let txt = ("Text".to_string(), vec!["txt".to_string()]);
    assert_eq!(request.filters, [txt]);
    ui.events();
    services.answer_file_dialog(Some(vec![path(&dir, "a.txt")]));
    ui.step();
    assert_eq!(
        results(&mut ui, d),
        result("file_selected", &path(&dir, "a.txt"))
    );
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    services.answer_file_dialog(None);
    ui.step();
    assert_eq!(results(&mut ui, d), result("canceled", ""));
    add_file_option(ui.registry(), d, "Keep", &[], 0).unwrap();
    popup_centered(ui.registry(), d, [0.0; 2]).unwrap();
    ui.step();
    assert!(visible(&ui, Some(d)), "options need the embedded dialog");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_api_table_invalidates_and_deselects() {
    use luna_abi::status::NOT_FOUND;
    let dir = temp("api", &["a.txt"]);
    let (mut ui, d) = shown(FILE_MODE_OPEN_FILE, &dir);
    std::fs::write(path(&dir, "b.txt"), "b").unwrap();
    let api = ui.app.api(file_dialog_api::NAME).unwrap();
    let node = FileDialogNode { dialog: Some(d) };
    file_dialog_api::invalidate(&api, &mut ui.app.registry, &node).unwrap();
    ui.step();
    assert_eq!(listed(&mut ui, d), ["a.txt", "b.txt"]);
    file_dialog_api::deselect_all(&api, &mut ui.app.registry, &node).unwrap();
    ui.step();
    assert_eq!(ok_state(&mut ui, d), ("Open".to_string(), true));
    let missing = FileDialogNode {
        dialog: Some(ui.root),
    };
    let got = file_dialog_api::invalidate(&api, &mut ui.app.registry, &missing);
    assert_eq!(got.err(), Some(NOT_FOUND));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn despawning_the_dialog_despawns_its_own_dialogs() {
    let dir = temp("despawn", &[]);
    let (mut ui, d) = shown(FILE_MODE_SAVE_FILE, &dir);
    let ask = parts(&ui, d).confirm_save.unwrap();
    ui.registry().despawn(d);
    ui.step();
    assert!(!ui.app.registry.contains(ask));
    std::fs::remove_dir_all(dir).unwrap();
}
