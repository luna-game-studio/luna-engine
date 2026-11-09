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
    let d = spawn(ui.world(), "file_dialog", None).unwrap();
    ui.get_mut::<UiFileDialog>(d).file_mode = mode;
    set_current_dir(ui.world(), d, dir).unwrap();
    popup_centered(ui.world(), d, [0.0; 2]).unwrap();
    ui.step();
    ui.events();
    (ui, d)
}

fn parts(ui: &UiTestApp, d: Entity) -> UiFileDialogParts {
    ui.get::<UiFileDialogParts>(d)
}

fn text_of(ui: &mut UiTestApp, e: Entity) -> String {
    text::text(ui.world(), e)
}

/// The names the file list shows, in order.
fn listed(ui: &mut UiTestApp, d: Entity) -> Vec<String> {
    let files = parts(ui, d).files.unwrap();
    let items = list_items(ui.world(), files);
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
