//! File dialogs (`file_dialog`; Godot's FileDialog): a confirmation dialog that browses the file
//! system through `luna_platform::fs` and picks a file, files or a folder, or hands the choice
//! to the OS's own dialog.
//!
//! State is Registry data on the dialog: `UiFileDialog` (mode, display, sort, toggles), the blobs
//! `luna-ui::current_dir`, `luna-ui::filters` (one Godot filter `patterns ; description ; mime`
//! per line), `luna-ui::filename_filter` and `luna-ui::root` (a folder the dialog cannot leave),
//! and the filename field's text (the current file). Favourite and recent folders are the blobs
//! `luna-ui::file_favorites` and `luna-ui::file_recents` on the `luna.ui` singleton, shared by
//! every dialog. `luna.ui` writes `UiFileDialogState`, the history (`luna-ui::history`) and the
//! parts (`UiFileDialogParts`).
//!
//! Before each layout the dialog applies what its parts reported since the last frame (buttons,
//! lists, fields, the OK and Cancel buttons), lists the folder again when anything the listing
//! shows changed, and keeps its buttons in line with its state. Results are events of the
//! dialog, after it hides: `file_selected` (payload the path), `files_selected` (the paths, one
//! per line), `dir_selected` (the folder) and `filename_filter_changed` (the filter).

use std::cmp::Ordering;
use std::hash::{DefaultHasher, Hash, Hasher};

use luna_ecs::{Entity, EventCursor, Registry, Symbol, component};
use luna_i18n::{Text, args, msg};
use luna_platform::{FileDialogRequest, fs};
use luna_platform_module::{INPUT_PRESSED, INPUT_REPEAT, InputEvent};

use super::button::{self, UiButton, UiButtonGroup, UiPressable};
use super::item_list::{self, ICON_MODE_LEFT, ICON_MODE_TOP, UiItemList, UiListItem};
use super::menu::{self, CHECKABLE_RADIO, UiMenuItem};
use super::menu_button::{self, UiMenuButton, UiOptionButton};
use super::{dialog, line_edit, range};
use crate::draw::UiTexture;
use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_ICON, ThemeValue};
use crate::text::{TEXT_BLOB, UiLabel};
use crate::*;

/// `UiFileDialog::file_mode` values (Godot's `FileMode`).
pub const FILE_MODE_OPEN_FILE: u8 = 0;
pub const FILE_MODE_OPEN_FILES: u8 = 1;
pub const FILE_MODE_OPEN_DIR: u8 = 2;
pub const FILE_MODE_OPEN_ANY: u8 = 3;
pub const FILE_MODE_SAVE_FILE: u8 = 4;

/// `UiFileDialog::display_mode` values.
pub const DISPLAY_THUMBNAILS: u8 = 0;
pub const DISPLAY_LIST: u8 = 1;

/// `UiFileDialog::sort` values (Godot's `FileSortOption`).
pub const SORT_NAME: u8 = 0;
pub const SORT_NAME_REVERSE: u8 = 1;
pub const SORT_TYPE: u8 = 2;
pub const SORT_TYPE_REVERSE: u8 = 3;
pub const SORT_MODIFIED: u8 = 4;
pub const SORT_MODIFIED_REVERSE: u8 = 5;

/// `UiFileDialog::customization` bits (Godot's `Customization`): which tools the dialog shows.
pub const CUSTOMIZE_HIDDEN_FILES: u32 = 1;
pub const CUSTOMIZE_CREATE_FOLDER: u32 = 2;
pub const CUSTOMIZE_FILE_FILTER: u32 = 4;
pub const CUSTOMIZE_FILE_SORT: u32 = 8;
pub const CUSTOMIZE_FAVORITES: u32 = 16;
pub const CUSTOMIZE_RECENT: u32 = 32;
pub const CUSTOMIZE_LAYOUT: u32 = 64;
pub const CUSTOMIZE_OVERWRITE_WARNING: u32 = 128;
pub const CUSTOMIZE_ALL: u32 = 255;

pub const CURRENT_DIR_BLOB: &str = "luna-ui::current_dir";
pub const FILTERS_BLOB: &str = "luna-ui::filters";
pub const FILENAME_FILTER_BLOB: &str = "luna-ui::filename_filter";
pub const ROOT_BLOB: &str = "luna-ui::root";
pub const HISTORY_BLOB: &str = "luna-ui::history";
/// On the `luna.ui` singleton: favourite and recent folders, one per line, each ending in `/`.
pub const FAVORITES_BLOB: &str = "luna-ui::file_favorites";
pub const RECENTS_BLOB: &str = "luna-ui::file_recents";
/// The name of an option control (a check box or option button in the dialog's options).
pub const NAME_BLOB: &str = "luna-ui::node_name";

const MAX_RECENTS: usize = 20;

/// The sort menu's items, by `SORT_*`.
const SORT_TEXTS: [&str; 6] = [
    "ui.file_dialog.sort.name",
    "ui.file_dialog.sort.name_reverse",
    "ui.file_dialog.sort.type",
    "ui.file_dialog.sort.type_reverse",
    "ui.file_dialog.sort.modified",
    "ui.file_dialog.sort.modified_reverse",
];

/// The messages of Godot's titles per mode; luna draws no window titles yet, the native dialog
/// and a reader get them.
pub(crate) const TITLES: [&str; 5] = [
    "ui.file_dialog.title.open_file",
    "ui.file_dialog.title.open_files",
    "ui.file_dialog.title.open_dir",
    "ui.file_dialog.title.open_any",
    "ui.file_dialog.title.save_file",
];

component! {
    /// A file dialog: `file_mode` (`FILE_MODE_*`), `display_mode` (`DISPLAY_*`), `sort`
    /// (`SORT_*`), the tools it shows (`customization`, `CUSTOMIZE_*` bits), whether it lists
    /// hidden files and shows the file name filter, and `use_native`: hand the choice to the
    /// OS's dialog when it has one and the dialog has no options.
    pub struct UiFileDialog {
        pub customization: u32,
        pub file_mode: u8,
        pub display_mode: u8,
        pub sort: u8,
        pub show_hidden: bool,
        pub show_filename_filter: bool,
        pub use_native: bool,
    }
}

impl Default for UiFileDialog {
    fn default() -> Self {
        UiFileDialog {
            customization: CUSTOMIZE_ALL,
            file_mode: FILE_MODE_SAVE_FILE,
            display_mode: DISPLAY_THUMBNAILS,
            sort: SORT_NAME,
            show_hidden: false,
            show_filename_filter: false,
            use_native: false,
        }
    }
}

component! {
    /// Written by `luna.ui`: keys of what the lists show (0 lists again), the place in the
    /// history (`luna-ui::history`, -1 empty) and whether a native dialog is open for it.
    #[derive(Default)]
    pub struct UiFileDialogState {
        pub listed: u64,
        pub places: u64,
        pub filters: u64,
        pub dir: u64,
        pub history_pos: i32,
        pub native: bool,
        pub select_first: bool,
    }
}

component! {
    /// An item of a file dialog's file list: a folder or a file.
    #[derive(Default)]
    pub struct UiFileEntry { pub dir: bool }
}

component! {
    /// Written by `luna.ui`: the widgets a file dialog is made of, which agents click and read.
    /// The last four are window roots of their own (the overwrite confirmation, the invalid
    /// name alert, the new folder dialog with its name field, and its failure alert).
    #[derive(Default)]
    pub struct UiFileDialogParts {
        pub main: Option<Entity>,
        pub back: Option<Entity>,
        pub forward: Option<Entity>,
        pub up: Option<Entity>,
        pub path: Option<Entity>,
        pub refresh: Option<Entity>,
        pub favorite: Option<Entity>,
        pub new_folder: Option<Entity>,
        pub places: Option<Entity>,
        pub favorites_box: Option<Entity>,
        pub favorites: Option<Entity>,
        pub favorite_up: Option<Entity>,
        pub favorite_down: Option<Entity>,
        pub recents_box: Option<Entity>,
        pub recents: Option<Entity>,
        pub hidden: Option<Entity>,
        pub thumbnails: Option<Entity>,
        pub list: Option<Entity>,
        pub find: Option<Entity>,
        pub sort: Option<Entity>,
        pub files: Option<Entity>,
        pub message: Option<Entity>,
        pub filename_filter_row: Option<Entity>,
        pub filename_filter: Option<Entity>,
        pub file_row: Option<Entity>,
        pub filename: Option<Entity>,
        pub filter: Option<Entity>,
        pub checks: Option<Entity>,
        pub selects: Option<Entity>,
        pub confirm_save: Option<Entity>,
        pub invalid: Option<Entity>,
        pub make_dir: Option<Entity>,
        pub make_dir_name: Option<Entity>,
        pub make_dir_error: Option<Entity>,
    }
}

component! {
    /// Input of the `luna.ui.file_dialog.v1` entries.
    #[derive(Default)]
    pub struct FileDialogNode { pub dialog: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.file_dialog.v1` entries.
    #[derive(Default)]
    pub struct FileDialogDone {}
}

luna_app::api! {
    /// Typed calls into `luna.ui.file_dialog.v1`.
    pub mod file_dialog_api = "luna.ui.file_dialog.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn invalidate(FileDialogNode) -> FileDialogDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn deselect_all(FileDialogNode) -> FileDialogDone;
    }
}

/// Provides `luna.ui.file_dialog.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(file_dialog_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, WRONG_PHASE};
    let Ok(i) = call.input::<FileDialogNode>() else {
        return INVALID;
    };
    let Some(w) = call.registry.write() else {
        return WRONG_PHASE;
    };
    let Some(d) = i.dialog.filter(|&d| w.contains(d) && is_file_dialog(w, d)) else {
        return NOT_FOUND;
    };
    if call.entry == 0 {
        invalidate(w, d);
    } else {
        deselect_all(w, d);
    }
    call.output(&FileDialogDone {})
}

/// The `luna.ui` reader of the event log the parts report through.
pub(crate) static DIALOG_EVENTS: luna_app::Slot<FileDialogEvents> = luna_app::Slot::new();

#[derive(Default)]
pub(crate) struct FileDialogEvents(Option<EventCursor>);

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiFileDialog>();
    registry.register::<UiFileDialogState>();
    registry.register::<UiFileDialogParts>();
    registry.register::<UiFileEntry>();
}

/// Defines the kind `file_dialog` when it is missing: a hidden confirmation dialog of
/// 640 × 360 that stays shown on OK.
pub(crate) fn define_kinds(registry: &mut Registry) {
    let Some(e) = kinds::define(registry, "file_dialog", "FileDialog") else {
        return;
    };
    let root = UiRoot {
        kind: ROOT_WINDOW,
        layer: WINDOW_LAYER,
        ..UiRoot::default()
    };
    let window = UiWindow {
        exclusive: true,
        wrap_controls: true,
        clamp_to_embedder: true,
        min_size: [200.0, 70.0],
        size: [640.0, 360.0],
        ..UiWindow::default()
    };
    let hidden = UiCanvas {
        visible: false,
        ..UiCanvas::default()
    };
    let dialog = dialog::UiDialog {
        hide_on_ok: false,
        with_cancel: true,
        ..dialog::UiDialog::default()
    };
    let state = UiFileDialogState {
        history_pos: -1,
        ..UiFileDialogState::default()
    };
    registry.insert(e, (root, window, hidden, dialog));
    registry.insert(e, (UiFileDialog::default(), state));
}

fn is_file_dialog(registry: &Registry, d: Entity) -> bool {
    registry.get::<UiFileDialog>(d).is_some() && registry.get::<UiNode>(d).is_some()
}

fn check(registry: &Registry, d: Entity) -> Result<UiFileDialog, String> {
    registry
        .get::<UiFileDialog>(d)
        .copied()
        .filter(|_| registry.get::<UiNode>(d).is_some())
        .ok_or_else(|| format!("entity {} is no file dialog", d.to_bits()))
}

// Blobs.

fn blob(registry: &mut Registry, e: Entity, name: &str) -> String {
    let id = registry.register_blob(name);
    String::from_utf8_lossy(registry.blob(e, id).unwrap_or_default()).into_owned()
}

/// Writes blob `name` of `e` when it differs; returns whether it did.
fn set_blob(registry: &mut Registry, e: Entity, name: &str, s: &str) -> bool {
    let id = registry.register_blob(name);
    if registry.blob(e, id) == Some(s.as_bytes()) {
        return false;
    }
    registry.set_blob(e, id, s.as_bytes().to_vec())
}

/// Writes what `e` shows when it differs: plain text into its blob, or a message bound.
fn set_text(registry: &mut Registry, e: Entity, s: impl Into<Text>) {
    match s.into() {
        Text::Plain(s) => {
            set_blob(registry, e, TEXT_BLOB, &s);
        }
        message => {
            text::set_text(registry, e, message);
        }
    }
}

fn lines(s: &str) -> Vec<String> {
    s.lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

fn global(registry: &mut Registry, name: &str) -> Vec<String> {
    match registry.find_singleton(UI) {
        Some(s) => lines(&blob(registry, s, name)),
        None => vec![],
    }
}

fn set_global(registry: &mut Registry, name: &str, dirs: &[String]) {
    let s = registry.singleton(UI);
    set_blob(registry, s, name, &dirs.join("\n"));
}

/// The favourite folders of every file dialog, each ending in `/` (Godot's static
/// `get_favorite_list`).
pub fn favorite_dirs(registry: &mut Registry) -> Vec<String> {
    global(registry, FAVORITES_BLOB)
}

pub fn set_favorite_dirs(registry: &mut Registry, dirs: &[String]) {
    set_global(registry, FAVORITES_BLOB, dirs);
}

/// The folders file dialogs picked from last, newest first (Godot's static `get_recent_list`).
pub fn recent_dirs(registry: &mut Registry) -> Vec<String> {
    global(registry, RECENTS_BLOB)
}

pub fn set_recent_dirs(registry: &mut Registry, dirs: &[String]) {
    set_global(registry, RECENTS_BLOB, dirs);
}

fn state(registry: &Registry, d: Entity) -> UiFileDialogState {
    registry
        .get::<UiFileDialogState>(d)
        .copied()
        .unwrap_or_default()
}

fn set_state(registry: &mut Registry, d: Entity, f: impl FnOnce(&mut UiFileDialogState)) {
    let mut s = state(registry, d);
    f(&mut s);
    if registry.get::<UiFileDialogState>(d) != Some(&s) {
        registry.insert(d, (s,));
    }
}

fn parts_of(registry: &Registry, d: Entity) -> UiFileDialogParts {
    registry
        .get::<UiFileDialogParts>(d)
        .copied()
        .unwrap_or_default()
}

// The current folder, file and path.

fn root(registry: &mut Registry, d: Entity) -> String {
    let r = blob(registry, d, ROOT_BLOB);
    if r.is_empty() {
        r
    } else {
        fs::absolute("/", &r)
    }
}

/// The folder dialog `d` shows (Godot's `current_dir`): its `luna-ui::current_dir` blob, else
/// its root, else the working folder.
pub fn current_dir(registry: &mut Registry, d: Entity) -> String {
    let dir = blob(registry, d, CURRENT_DIR_BLOB);
    if !dir.is_empty() {
        return dir;
    }
    let r = root(registry, d);
    if r.is_empty() { fs::working_dir() } else { r }
}

/// Opens folder `dir` (relative to the current folder; `~` is home) in dialog `d`, a step in
/// its history. Fails for a missing folder and one outside the dialog's root (Godot's
/// `_change_dir`).
pub fn set_current_dir(registry: &mut Registry, d: Entity, dir: &str) -> Result<(), String> {
    check(registry, d)?;
    let base = current_dir(registry, d);
    let new = fs::absolute(&base, dir);
    if !fs::is_dir(&new) {
        return Err(format!("{new} is no folder"));
    }
    let r = root(registry, d);
    if !r.is_empty() && !std::path::Path::new(&new).starts_with(&r) {
        return Err(format!("{new} is outside {r}"));
    }
    set_blob(registry, d, CURRENT_DIR_BLOB, &new);
    Ok(())
}

/// Sets the folder dialog `d` cannot leave (Godot's `root_subfolder`); it must exist. The
/// dialog opens it and forgets its history; empty lets it go anywhere.
pub fn set_root(registry: &mut Registry, d: Entity, root: &str) -> Result<(), String> {
    check(registry, d)?;
    let r = if root.is_empty() {
        String::new()
    } else {
        fs::absolute(&current_dir(registry, d), root)
    };
    if !r.is_empty() && !fs::is_dir(&r) {
        return Err(format!("{r} is no folder"));
    }
    set_blob(registry, d, ROOT_BLOB, &r);
    if !r.is_empty() {
        set_blob(registry, d, CURRENT_DIR_BLOB, &r);
    }
    set_blob(registry, d, HISTORY_BLOB, "");
    set_state(registry, d, |s| s.history_pos = -1);
    Ok(())
}

/// The text of dialog `d`'s file name field (Godot's `current_file`).
pub fn current_file(registry: &mut Registry, d: Entity) -> String {
    match ensure_parts(registry, d).and_then(|p| p.filename) {
        Some(f) => text::text(registry, f),
        None => String::new(),
    }
}

/// Puts `file` in dialog `d`'s file name field (Godot's `set_current_file`).
pub fn set_current_file(registry: &mut Registry, d: Entity, file: &str) -> Result<(), String> {
    check(registry, d)?;
    if let Some(f) = ensure_parts(registry, d).and_then(|p| p.filename) {
        set_text(registry, f, file);
    }
    Ok(())
}

/// The current folder joined with the current file (Godot's `current_path`).
pub fn current_path(registry: &mut Registry, d: Entity) -> String {
    let dir = current_dir(registry, d);
    let file = current_file(registry, d);
    fs::absolute(&dir, &file)
}

/// Opens the folder of `path` and puts its file name in the field (Godot's `set_current_path`).
pub fn set_current_path(registry: &mut Registry, d: Entity, path: &str) -> Result<(), String> {
    check(registry, d)?;
    let p = std::path::Path::new(path);
    match (
        p.parent().filter(|p| !p.as_os_str().is_empty()),
        p.file_name(),
    ) {
        (Some(dir), file) => {
            set_current_dir(registry, d, &dir.to_string_lossy())?;
            let file = file.map_or(String::new(), |f| f.to_string_lossy().into_owned());
            set_current_file(registry, d, &file)
        }
        (None, _) => set_current_file(registry, d, path),
    }
}

/// Adds filter `patterns` (comma-separated, such as `*.png, *.jpg`) with `description` to
/// dialog `d` (Godot's `add_filter`). Patterns starting with a dot are refused.
pub fn add_filter(
    registry: &mut Registry,
    d: Entity,
    patterns: &str,
    description: &str,
) -> Result<(), String> {
    check(registry, d)?;
    if patterns.starts_with('.') {
        return Err("a filter is \"name.extension\" and cannot start with a dot".into());
    }
    let mut all = lines(&blob(registry, d, FILTERS_BLOB));
    all.push(if description.is_empty() {
        patterns.to_string()
    } else {
        format!("{patterns} ; {description}")
    });
    set_blob(registry, d, FILTERS_BLOB, &all.join("\n"));
    Ok(())
}

pub fn clear_filters(registry: &mut Registry, d: Entity) -> Result<(), String> {
    check(registry, d)?;
    set_blob(registry, d, FILTERS_BLOB, "");
    Ok(())
}

/// Lists only names holding `filter` (ignoring case) in dialog `d`; emits
/// `filename_filter_changed` when it changes (Godot's `set_filename_filter`).
pub fn set_filename_filter(registry: &mut Registry, d: Entity, filter: &str) -> Result<(), String> {
    set_filename_filter_by(registry, d, filter, events::CAUSE_API)
}

fn set_filename_filter_by(
    registry: &mut Registry,
    d: Entity,
    filter: &str,
    cause: u32,
) -> Result<(), String> {
    check(registry, d)?;
    if set_blob(registry, d, FILENAME_FILTER_BLOB, filter) {
        let ev = events::event(registry, "filename_filter_changed", cause, d);
        events::emit(registry, ev, filter.as_bytes());
    }
    Ok(())
}

/// Lists dialog `d`'s folder again before the next layout (Godot's `invalidate`).
pub fn invalidate(registry: &mut Registry, d: Entity) {
    set_state(registry, d, |s| {
        s.listed = 0;
        s.places = 0;
    });
}

/// Deselects every file of dialog `d` (Godot's `deselect_all`).
pub fn deselect_all(registry: &mut Registry, d: Entity) {
    if let Some(f) = parts_of(registry, d).files {
        let _ = item_list::deselect_all_items(registry, f);
    }
}

/// Adds an option to dialog `d` (Godot's `add_option`): a check box named `name`, on when
/// `default` is 1, without `values`; else a label and an option button holding `values` with
/// item `default` selected. Returns the control; its `luna-ui::node_name` blob is the option's name.
pub fn add_file_option(
    registry: &mut Registry,
    d: Entity,
    name: &str,
    values: &[&str],
    default: i32,
) -> Result<Entity, String> {
    check(registry, d)?;
    let p = ensure_parts(registry, d).unwrap();
    let c = if values.is_empty() {
        let c = spawn(registry, "check_box", p.checks)?;
        set_text(registry, c, name);
        button::set_pressed_silent(registry, c, default.clamp(0, 1) == 1);
        c
    } else {
        let l = spawn(registry, "label", p.selects)?;
        set_text(registry, l, name);
        let c = spawn(registry, "option_button", p.selects)?;
        for v in values {
            menu_button::option_add_item(registry, c, v, None, -1)?;
        }
        menu_button::option_select(registry, c, default.clamp(0, values.len() as i32 - 1))?;
        c
    };
    set_blob(registry, c, NAME_BLOB, name);
    Ok(c)
}

/// Each option of dialog `d` with its value (Godot's `get_selected_options`): check boxes
/// first (1 on, 0 off), then option buttons (the selected item), each in the order added.
pub fn selected_file_options(registry: &mut Registry, d: Entity) -> Vec<(String, i32)> {
    let p = parts_of(registry, d);
    let mut out = Vec::new();
    for c in p.checks.map_or(vec![], |c| tree::children(registry, c)) {
        if let Some(&b) = registry.get::<UiPressable>(c) {
            out.push((blob(registry, c, NAME_BLOB), b.pressed as i32));
        }
    }
    for c in p.selects.map_or(vec![], |c| tree::children(registry, c)) {
        if let Some(&o) = registry.get::<UiOptionButton>(c) {
            out.push((blob(registry, c, NAME_BLOB), o.selected));
        }
    }
    out
}

fn has_options(registry: &Registry, p: &UiFileDialogParts) -> bool {
    [p.checks, p.selects]
        .into_iter()
        .flatten()
        .any(|c| !tree::children(registry, c).is_empty())
}

// Parts.

fn icon(registry: &Registry, d: Entity, name: &str) -> Option<Entity> {
    match style::resolve(registry, d, DATA_ICON, name, "") {
        ThemeValue::Icon(e) => e,
        _ => None,
    }
}

fn color(registry: &Registry, d: Entity, name: &str) -> [f32; 4] {
    match style::resolve(registry, d, DATA_COLOR, name, "") {
        ThemeValue::Color(c) => c,
        _ => [1.0; 4],
    }
}

fn constant(registry: &Registry, d: Entity, name: &str) -> i32 {
    match style::resolve(registry, d, DATA_CONSTANT, name, "") {
        ThemeValue::Constant(c) => c,
        _ => 0,
    }
}

fn node(registry: &mut Registry, kind: &str, parent: Entity) -> Entity {
    spawn(registry, kind, Some(parent)).expect("a file dialog part's parent is a node")
}

fn expand(registry: &mut Registry, e: Entity, axis: usize) {
    let _ = set_size_flags(registry, e, axis, SIZE_FILL | SIZE_EXPAND);
}

/// A label showing message `key`; a heading with `header`.
fn label(registry: &mut Registry, parent: Entity, key: &str, header: bool) -> Entity {
    let l = node(registry, "label", parent);
    set_text(registry, l, msg(key));
    if header {
        let v = registry.intern("HeaderSmall").0;
        registry.get_mut::<UiStyle>(l).unwrap().variation = v;
    }
    l
}

/// A screen reader names `field` by `label`.
fn labelled(registry: &mut Registry, field: Entity, label: Entity) {
    a11y::set_relations(registry, field, &[(a11y::REL_LABELLED_BY, label)]);
}

/// A flat icon button with message `tooltip` (none when empty); a toggle one with `toggle`.
fn tool(registry: &mut Registry, parent: Entity, tooltip: &str, toggle: bool) -> Entity {
    let b = node(registry, "button", parent);
    let v = registry.intern("FlatButton").0;
    registry.get_mut::<UiStyle>(b).unwrap().variation = v;
    if !tooltip.is_empty() {
        input::set_tooltip(registry, b, msg(tooltip));
    }
    registry.get_mut::<UiPressable>(b).unwrap().toggle_mode = toggle;
    b
}

fn list(registry: &mut Registry, parent: Entity) -> Entity {
    let l = node(registry, "item_list", parent);
    expand(registry, l, 1);
    l
}

/// A dialog window of `kind` showing `text`, owned by file dialog `d`.
fn child_dialog(registry: &mut Registry, d: Entity, kind: &str, text: impl Into<Text>) -> Entity {
    let c = spawn(registry, kind, None).expect("dialog kinds are defined");
    registry.get_mut::<UiWindow>(c).unwrap().owner = Some(d);
    let part = registry.intern("file_dialog_child").0;
    registry.insert(
        c,
        (UiPart {
            owner: Some(d),
            part,
        },),
    );
    set_text(registry, c, text);
    c
}

/// Makes the parts of file dialog `d` unless it has them; returns them.
fn ensure_parts(registry: &mut Registry, d: Entity) -> Option<UiFileDialogParts> {
    if !is_file_dialog(registry, d) {
        return None;
    }
    if let Some(&p) = registry.get::<UiFileDialogParts>(d) {
        return Some(p);
    }
    let main = node(registry, "vbox", d);
    let part = registry.intern("main").0;
    registry.insert(
        main,
        (UiPart {
            owner: Some(d),
            part,
        },),
    );

    let top = node(registry, "hbox", main);
    let back = tool(registry, top, "ui.file_dialog.back", false);
    let forward = tool(registry, top, "ui.file_dialog.forward", false);
    let up = tool(registry, top, "ui.file_dialog.up", false);
    let path_label = label(registry, top, "ui.file_dialog.path", false);
    let path = node(registry, "line_edit", top);
    labelled(registry, path, path_label);
    expand(registry, path, 0);
    let refresh = tool(registry, top, "ui.file_dialog.refresh", false);
    let favorite = tool(registry, top, "ui.file_dialog.favorite", true);
    node(registry, "vseparator", top);
    let new_folder = tool(registry, top, "ui.file_dialog.new_folder", false);

    let split = node(registry, "hsplit", main);
    expand(registry, split, 1);
    let places = node(registry, "vsplit", split);
    let favorites_box = node(registry, "vbox", places);
    expand(registry, favorites_box, 1);
    let head = node(registry, "hbox", favorites_box);
    let l = label(registry, head, "ui.file_dialog.favorites", true);
    expand(registry, l, 0);
    let favorite_up = tool(registry, head, "", false);
    let favorite_down = tool(registry, head, "", false);
    a11y::set_name(registry, favorite_up, msg("ui.file_dialog.favorite_up"));
    a11y::set_name(registry, favorite_down, msg("ui.file_dialog.favorite_down"));
    let favorites = list(registry, favorites_box);
    labelled(registry, favorites, l);
    let recents_box = node(registry, "vbox", places);
    expand(registry, recents_box, 1);
    let recents_label = label(registry, recents_box, "ui.file_dialog.recent", true);
    let recents = list(registry, recents_box);
    labelled(registry, recents, recents_label);

    let files_box = node(registry, "vbox", split);
    expand(registry, files_box, 0);
    let lower = node(registry, "hbox", files_box);
    let files_label = label(registry, lower, "ui.file_dialog.files", true);
    expand(registry, files_label, 0);
    let hidden = tool(registry, lower, "ui.file_dialog.hidden", true);
    node(registry, "vseparator", lower);
    let group = registry.spawn((UiButtonGroup::default(),));
    let thumbnails = tool(registry, lower, "ui.file_dialog.thumbnails", true);
    let list_mode = tool(registry, lower, "ui.file_dialog.list", true);
    for b in [thumbnails, list_mode] {
        registry.get_mut::<UiPressable>(b).unwrap().group = Some(group);
    }
    node(registry, "vseparator", lower);
    let find = tool(registry, lower, "ui.file_dialog.find", true);
    let sort = node(registry, "menu_button", lower);
    let v = registry.intern("FlatMenuButton").0;
    registry.get_mut::<UiStyle>(sort).unwrap().variation = v;
    registry.get_mut::<UiButton>(sort).unwrap().flat = false;
    input::set_tooltip(registry, sort, msg("ui.file_dialog.sort"));
    let menu = menu_button::button_popup(registry, sort).expect("a menu button has a menu");
    for (id, t) in SORT_TEXTS.iter().enumerate() {
        menu::add_check_item(registry, menu, msg(*t), id as i64, CHECKABLE_RADIO).expect("a menu");
    }

    let files = list(registry, files_box);
    labelled(registry, files, files_label);
    registry
        .get_mut::<UiItemList>(files)
        .unwrap()
        .allow_rmb_select = true;
    let message = node(registry, "label", files);
    registry.get_mut::<UiNode>(message).unwrap().flags |= NODE_PART;
    let part = registry.intern("message").0;
    registry.insert(
        message,
        (UiPart {
            owner: Some(files),
            part,
        },),
    );
    registry.get_mut::<UiPlace>(message).unwrap().anchors = [0.0, 0.0, 1.0, 1.0];
    let l = *registry.get::<UiLabel>(message).unwrap();
    registry.insert(
        message,
        (UiLabel {
            h_align: text::ALIGN_H_CENTER,
            v_align: text::VALIGN_CENTER,
            ..l
        },),
    );
    registry.get_mut::<UiCanvas>(message).unwrap().visible = false;

    let filename_filter_row = node(registry, "hbox", files_box);
    registry
        .get_mut::<UiCanvas>(filename_filter_row)
        .unwrap()
        .visible = false;
    let filter_label = label(
        registry,
        filename_filter_row,
        "ui.file_dialog.filter",
        false,
    );
    let filename_filter = node(registry, "line_edit", filename_filter_row);
    labelled(registry, filename_filter, filter_label);
    expand(registry, filename_filter, 0);
    let file_row = node(registry, "hbox", files_box);
    let file_label = label(registry, file_row, "ui.file_dialog.file", false);
    let filename = node(registry, "line_edit", file_row);
    labelled(registry, filename, file_label);
    expand(registry, filename, 0);
    let _ = set_stretch_ratio(registry, filename, 4.0);
    let filter = node(registry, "option_button", file_row);
    expand(registry, filter, 0);
    let _ = set_stretch_ratio(registry, filter, 3.0);
    registry
        .get_mut::<UiOptionButton>(filter)
        .unwrap()
        .fit_to_longest_item = false;

    let checks = node(registry, "hflow", main);
    registry.get_mut::<UiFlow>(checks).unwrap().alignment = ALIGN_CENTER;
    let selects = node(registry, "grid", main);
    registry.get_mut::<UiGrid>(selects).unwrap().columns = 2;
    let _ = set_size_flags(registry, selects, 0, SIZE_SHRINK_CENTER);

    let confirm_save = child_dialog(registry, d, "confirmation_dialog", "");
    let invalid = child_dialog(
        registry,
        d,
        "accept_dialog",
        msg("ui.file_dialog.invalid_name"),
    );
    let make_dir = child_dialog(registry, d, "confirmation_dialog", "");
    let vb = node(registry, "vbox", make_dir);
    let name_label = label(registry, vb, "ui.file_dialog.name", false);
    let make_dir_name = node(registry, "line_edit", vb);
    labelled(registry, make_dir_name, name_label);
    let make_dir_error = child_dialog(
        registry,
        d,
        "accept_dialog",
        msg("ui.file_dialog.folder_failed"),
    );

    let p = UiFileDialogParts {
        main: Some(main),
        back: Some(back),
        forward: Some(forward),
        up: Some(up),
        path: Some(path),
        refresh: Some(refresh),
        favorite: Some(favorite),
        new_folder: Some(new_folder),
        places: Some(places),
        favorites_box: Some(favorites_box),
        favorites: Some(favorites),
        favorite_up: Some(favorite_up),
        favorite_down: Some(favorite_down),
        recents_box: Some(recents_box),
        recents: Some(recents),
        hidden: Some(hidden),
        thumbnails: Some(thumbnails),
        list: Some(list_mode),
        find: Some(find),
        sort: Some(sort),
        files: Some(files),
        message: Some(message),
        filename_filter_row: Some(filename_filter_row),
        filename_filter: Some(filename_filter),
        file_row: Some(file_row),
        filename: Some(filename),
        filter: Some(filter),
        checks: Some(checks),
        selects: Some(selects),
        confirm_save: Some(confirm_save),
        invalid: Some(invalid),
        make_dir: Some(make_dir),
        make_dir_name: Some(make_dir_name),
        make_dir_error: Some(make_dir_error),
    };
    registry.insert(d, (p,));
    set_icons(registry, d);
    Some(p)
}

/// Gives the tool buttons their theme icons.
fn set_icons(registry: &mut Registry, d: Entity) {
    let p = parts_of(registry, d);
    for (b, name) in [
        (p.back, "back_folder"),
        (p.forward, "forward_folder"),
        (p.up, "parent_folder"),
        (p.refresh, "reload"),
        (p.favorite, "favorite"),
        (p.new_folder, "create_folder"),
        (p.favorite_up, "favorite_up"),
        (p.favorite_down, "favorite_down"),
        (p.hidden, "toggle_hidden"),
        (p.thumbnails, "thumbnail_mode"),
        (p.list, "list_mode"),
        (p.find, "toggle_filename_filter"),
        (p.sort, "sort"),
    ] {
        let Some(b) = b else { continue };
        let i = icon(registry, d, name);
        if let Some(ub) = registry.get_mut::<UiButton>(b)
            && ub.icon != i
        {
            ub.icon = i;
        }
    }
}

// Listing.

/// Godot's `filenocasecmp_to`: leading `_` sorts before everything but `.`, leading dots
/// first, then letters ignoring case and digit runs as numbers.
fn file_cmp(a: &str, b: &str) -> Ordering {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    let at = |s: &[char], k: usize| s.get(k).copied().unwrap_or('\0');
    while (at(&a, i) == '_' && j < b.len()) || (i < a.len() && at(&b, j) == '_') {
        if at(&a, i) != '_' {
            return if at(&a, i) == '.' {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        } else if at(&b, j) != '_' {
            return if at(&b, j) == '.' {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        i += 1;
        j += 1;
    }
    while at(&a, i) == '.' || at(&b, j) == '.' {
        if at(&a, i) != '.' {
            return Ordering::Greater;
        }
        i += 1;
        if at(&b, j) != '.' {
            return Ordering::Less;
        }
        j += 1;
        if j >= b.len() {
            return Ordering::Greater;
        }
        if i >= a.len() {
            return Ordering::Less;
        }
    }
    while i < a.len() {
        if j >= b.len() {
            return Ordering::Greater;
        }
        let (x, y) = (a[i], b[j]);
        if x.is_ascii_digit() {
            if !y.is_ascii_digit() {
                return Ordering::Less;
            }
            let run = |s: &[char], k: &mut usize| {
                let start = *k;
                while at(s, *k).is_ascii_digit() {
                    *k += 1;
                }
                let digits: String = s[start..*k].iter().collect();
                digits.trim_start_matches('0').to_string()
            };
            let (n, m) = (run(&a, &mut i), run(&b, &mut j));
            let o = n.len().cmp(&m.len()).then_with(|| n.cmp(&m));
            if o != Ordering::Equal {
                return o;
            }
        } else if y.is_ascii_digit() {
            return Ordering::Greater;
        } else {
            let up = |c: char| c.to_uppercase().next().unwrap_or(c);
            let o = up(x).cmp(&up(y));
            if o != Ordering::Equal {
                return o;
            }
            i += 1;
            j += 1;
        }
    }
    if j < b.len() {
        Ordering::Less
    } else {
        Ordering::Equal
    }
}

/// Godot's `matchn`: `*` matches any run, `?` one character but a dot, ignoring case.
fn matchn(s: &str, pattern: &str) -> bool {
    fn go(p: &[char], s: &[char]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some('*') => go(&p[1..], s) || (!s.is_empty() && go(p, &s[1..])),
            Some('?') => !s.is_empty() && s[0] != '.' && go(&p[1..], &s[1..]),
            Some(&c) => {
                !s.is_empty() && s[0].to_uppercase().eq(c.to_uppercase()) && go(&p[1..], &s[1..])
            }
        }
    }
    let (p, s): (Vec<char>, Vec<char>) = (pattern.chars().collect(), s.chars().collect());
    !p.is_empty() && !s.is_empty() && go(&p, &s)
}

/// Filter line `f`'s patterns (`*.png, *.jpg ; Images` → `["*.png", "*.jpg"]`).
fn patterns_of(f: &str) -> Vec<String> {
    let f = f.split(';').next().unwrap_or("");
    f.split(',').map(|p| p.trim().to_string()).collect()
}

/// The patterns the selected filter matches; empty for All Files.
fn active_patterns(filters: &[String], selected: i32) -> Vec<String> {
    let all_files = filters.len() as i32 + (filters.len() > 1) as i32;
    if selected == all_files {
        vec![]
    } else if filters.len() > 1 && selected == 0 {
        filters.iter().flat_map(|f| patterns_of(f)).collect()
    } else {
        let idx = selected - (filters.len() > 1) as i32;
        filters
            .get(idx.max(0) as usize)
            .filter(|_| idx >= 0)
            .map_or(vec![], |f| patterns_of(f))
    }
}

fn selected_filter(registry: &Registry, p: &UiFileDialogParts) -> i32 {
    p.filter
        .and_then(|f| registry.get::<UiOptionButton>(f))
        .map_or(0, |o| o.selected)
}

/// A key of `v` that is never 0 (0 asks for a new listing).
fn key(v: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish() | 1
}

/// Rebuilds the filter option button from the filters (Godot's `update_filters`).
fn update_filters(registry: &mut Registry, filter: Entity, filters: &[String]) {
    let _ = menu_button::option_clear(registry, filter);
    let add = |registry: &mut Registry, t: Text| {
        let _ = menu_button::option_add_item(registry, filter, t, None, -1);
    };
    if filters.len() > 1 {
        let shown: Vec<String> = filters
            .iter()
            .take(5)
            .map(|f| f.split(';').next().unwrap_or("").trim().to_string())
            .filter(|f| !f.is_empty())
            .collect();
        let mut all = shown.join(", ");
        if filters.len() > 5 {
            all += ", ...";
        }
        let recognized = msg("ui.file_dialog.filters.recognized");
        add(registry, recognized.with(args! { filters: all }).into());
    }
    for f in filters {
        let mut it = f.split(';').map(str::trim);
        let flt = it.next().unwrap_or("");
        match it.next().filter(|d| !d.is_empty()) {
            Some(desc) => add(registry, format!("{desc} ({flt})").into()),
            None => add(registry, format!("({flt})").into()),
        }
    }
    add(registry, msg("ui.file_dialog.filters.all").into());
}

/// Lists the current folder in the file list (Godot's `update_file_list`).
fn update_file_list(registry: &mut Registry, d: Entity, fd: &UiFileDialog, p: &UiFileDialogParts) {
    let Some(files) = p.files else { return };
    for it in item_list::list_items(registry, files) {
        registry.despawn(it);
    }
    let thumbs = fd.display_mode == DISPLAY_THUMBNAILS;
    let file_icon = icon(registry, d, "file");
    let small = file_icon
        .and_then(|i| registry.get::<UiTexture>(i))
        .map_or([16, 16], |t| [t.width as i32, t.height as i32]);
    let l = *registry.get::<UiItemList>(files).unwrap();
    let l = if thumbs {
        let t = constant(registry, d, "thumbnail_size");
        UiItemList {
            max_columns: 0,
            icon_mode: ICON_MODE_TOP,
            fixed_column_width: t * 3 / 2,
            max_text_lines: 2,
            text_overrun: text::OVERRUN_TRIM_ELLIPSIS,
            fixed_icon_size: [t, t],
            ..l
        }
    } else {
        UiItemList {
            icon_mode: ICON_MODE_LEFT,
            max_columns: 1,
            max_text_lines: 1,
            fixed_column_width: 0,
            fixed_icon_size: small,
            ..l
        }
    };
    if registry.get::<UiItemList>(files) != Some(&l) {
        registry.insert(files, (l,));
    }
    if let Ok(s) = item_list::item_list_scroll_bars(registry, files) {
        let _ = range::set_value_silent(registry, s[0], 0.0);
    }

    let dir = current_dir(registry, d);
    let listing = fs::read_dir(&dir);
    if let Some(m) = p.message {
        set_text(registry, m, msg("ui.file_dialog.no_permission"));
        set_shown(registry, m, listing.is_err());
    }
    let entries: Vec<_> = listing
        .unwrap_or_default()
        .into_iter()
        .filter(|e| fd.show_hidden || !e.hidden)
        .collect();
    let filters = lines(&blob(registry, d, FILTERS_BLOB));
    let patterns = active_patterns(&filters, selected_filter(registry, p));
    let name_filter = blob(registry, d, FILENAME_FILTER_BLOB).to_lowercase();
    let keep = |n: &str| name_filter.is_empty() || n.to_lowercase().contains(&name_filter);
    let by_time = matches!(fd.sort, SORT_MODIFIED | SORT_MODIFIED_REVERSE);
    let reverse = matches!(
        fd.sort,
        SORT_NAME_REVERSE | SORT_TYPE_REVERSE | SORT_MODIFIED_REVERSE
    );

    let mut dirs: Vec<_> = entries.iter().filter(|e| e.dir && keep(&e.name)).collect();
    if by_time {
        dirs.sort_by_key(|e| std::cmp::Reverse(e.modified));
    } else {
        dirs.sort_by(|a, b| file_cmp(&a.name, &b.name));
    }
    if reverse && fd.sort != SORT_TYPE_REVERSE {
        dirs.reverse();
    }
    let mut found: Vec<_> = entries
        .iter()
        .filter(|e| !e.dir && keep(&e.name))
        .filter_map(|e| {
            let m = patterns.iter().find(|pt| matchn(&e.name, pt));
            (patterns.is_empty() || m.is_some()).then(|| (e, m.cloned().unwrap_or_default()))
        })
        .collect();
    let type_key = |n: &str| {
        let p = std::path::Path::new(n);
        let ext = p
            .extension()
            .map_or(String::new(), |e| e.to_string_lossy().into_owned());
        let stem = n
            .strip_suffix(&format!(".{ext}"))
            .filter(|_| !ext.is_empty())
            .unwrap_or(n);
        format!("{ext}{stem}")
    };
    match fd.sort {
        SORT_TYPE | SORT_TYPE_REVERSE => {
            found.sort_by(|a, b| file_cmp(&type_key(&a.0.name), &type_key(&b.0.name)))
        }
        SORT_MODIFIED | SORT_MODIFIED_REVERSE => {
            found.sort_by_key(|e| std::cmp::Reverse(e.0.modified))
        }
        _ => found.sort_by(|a, b| file_cmp(&a.0.name, &b.0.name)),
    }
    if reverse {
        found.reverse();
    }

    let (folder, file) = if thumbs {
        (
            icon(registry, d, "folder_thumbnail"),
            icon(registry, d, "file_thumbnail"),
        )
    } else {
        (icon(registry, d, "folder"), file_icon)
    };
    let (folder_color, file_color) = (
        color(registry, d, "folder_icon_color"),
        color(registry, d, "file_icon_color"),
    );
    for e in dirs {
        add_entry(registry, files, &e.name, true, folder, folder_color, false);
    }
    let filename = p
        .filename
        .map_or(String::new(), |f| text::text(registry, f));
    for (e, matched) in found {
        let disabled = fd.file_mode == FILE_MODE_OPEN_DIR;
        let it = add_entry(registry, files, &e.name, false, file, file_color, disabled);
        if filename == e.name || matched == e.name {
            let _ = item_list::select_item(registry, files, it, false);
        }
    }
    if fd.file_mode != FILE_MODE_SAVE_FILE
        && fd.file_mode != FILE_MODE_OPEN_DIR
        && item_list::selected_items(registry, files).is_empty()
    {
        select_first(registry, d, p);
    }
}

fn add_entry(
    registry: &mut Registry,
    list: Entity,
    name: &str,
    dir: bool,
    icon: Option<Entity>,
    modulate: [f32; 4],
    disabled: bool,
) -> Entity {
    let it = node(registry, "list_item", list);
    set_text(registry, it, name);
    let li = *registry.get::<UiListItem>(it).unwrap();
    registry.insert(
        it,
        (
            UiListItem {
                icon,
                icon_modulate: modulate,
                disabled,
                ..li
            },
            UiFileEntry { dir },
        ),
    );
    it
}

/// Selects the first file list item as if clicked (Godot's `_file_list_select_first`).
fn select_first(registry: &mut Registry, d: Entity, p: &UiFileDialogParts) {
    let Some(files) = p.files else { return };
    if let Some(&first) = item_list::list_items(registry, files).first() {
        let _ = item_list::select_item(registry, files, first, true);
        file_selected(registry, d, first);
    }
}

/// Rebuilds the favourite and recent lists (Godot's `_update_favorite_list` and
/// `_update_recent_list`), dropping missing folders, and lights the current favourite.
fn update_places(registry: &mut Registry, d: Entity, p: &UiFileDialogParts) {
    let dir = current_dir(registry, d);
    let r = root(registry, d);
    let folder = icon(registry, d, "folder");
    let c = color(registry, d, "folder_icon_color");
    for (list, name) in [(p.favorites, FAVORITES_BLOB), (p.recents, RECENTS_BLOB)] {
        let Some(list) = list else { continue };
        for it in item_list::list_items(registry, list) {
            registry.despawn(it);
        }
        let mut all = global(registry, name);
        all.retain(|f| !f.starts_with(&r) || fs::is_dir(f));
        set_global(registry, name, &all);
        for f in all.iter().filter(|f| f.starts_with(&r) && f.ends_with('/')) {
            let path = f.trim_end_matches('/');
            let shown = std::path::Path::new(path)
                .file_name()
                .map_or("/".to_string(), |n| n.to_string_lossy().into_owned());
            let it = add_entry(registry, list, &shown, true, folder, c, false);
            set_blob(registry, it, TOOLTIP_BLOB, f);
            let current = path == dir || (path.is_empty() && dir == "/");
            if name == FAVORITES_BLOB && current {
                let _ = item_list::select_item(registry, list, it, true);
            }
        }
    }
}

/// Godot's `_save_to_recent`: the current folder goes first, once, keeping 20.
fn save_to_recent(registry: &mut Registry, d: Entity) {
    let dir = format!("{}/", current_dir(registry, d).trim_end_matches('/'));
    let mut all = recent_dirs(registry);
    all.retain(|r| *r != dir);
    all.insert(0, dir);
    all.truncate(MAX_RECENTS);
    set_recent_dirs(registry, &all);
}

// Behaviour.

fn emit(registry: &mut Registry, d: Entity, kind: &str, payload: &str, cause: u32) {
    let ev = events::event(registry, kind, cause, d);
    events::emit(registry, ev, payload.as_bytes());
}

fn entry_of(registry: &mut Registry, it: Entity) -> (String, bool) {
    let dir = registry.get::<UiFileEntry>(it).is_some_and(|e| e.dir);
    (text::text(registry, it), dir)
}

fn selection(registry: &mut Registry, p: &UiFileDialogParts) -> Vec<(String, bool)> {
    let Some(files) = p.files else { return vec![] };
    let items = item_list::selected_items(registry, files);
    items.into_iter().map(|it| entry_of(registry, it)).collect()
}

/// A file list item was selected (Godot's `_file_list_selected`): a file's name goes into the
/// file name field, a folder clears it in the open modes.
fn file_selected(registry: &mut Registry, d: Entity, it: Entity) {
    let (name, dir) = entry_of(registry, it);
    let p = parts_of(registry, d);
    let mode = check(registry, d).map_or(0, |f| f.file_mode);
    if let Some(f) = p.filename {
        if !dir {
            set_text(registry, f, &name);
        } else if mode != FILE_MODE_SAVE_FILE {
            set_text(registry, f, "");
        }
    }
}

/// Godot's `_dir_submitted`: the path field's text, under the root when there is one.
fn dir_submitted(registry: &mut Registry, d: Entity, text: &str) {
    let r = root(registry, d);
    let dir = if r.is_empty() {
        text.to_string()
    } else {
        fs::absolute(&r, text.trim_start_matches('/'))
    };
    let _ = set_current_dir(registry, d, &dir);
    clear_file_unless_saving(registry, d);
}

fn clear_file_unless_saving(registry: &mut Registry, d: Entity) {
    if check(registry, d).is_ok_and(|f| f.file_mode != FILE_MODE_SAVE_FILE) {
        let _ = set_current_file(registry, d, "");
    }
}

/// Hides dialog `d`, saves its folder to the recent ones and emits `kind` (Godot emits after
/// hiding).
fn done(registry: &mut Registry, d: Entity, kind: &str, payload: &str, cause: u32) {
    save_to_recent(registry, d);
    let _ = hide_window(registry, d);
    emit(registry, d, kind, payload, cause);
}

/// Whether `path` passes the selected filter; when a specific filter rejects it, its first
/// extension is appended (Godot's save validation). `None` when nothing fits.
fn validated(filters: &[String], selected: i32, path: &str) -> Option<String> {
    let all_files = filters.len() as i32 + (filters.len() > 1) as i32;
    if selected == all_files {
        return Some(path.to_string());
    }
    let matches = |f: &String| patterns_of(f).iter().any(|pt| matchn(path, pt));
    if filters.len() > 1 && selected == 0 {
        return filters.iter().any(matches).then(|| path.to_string());
    }
    let idx = selected - (filters.len() > 1) as i32;
    match filters.get(idx.max(0) as usize).filter(|_| idx >= 0) {
        Some(f) if !matches(f) => {
            let first = patterns_of(f).into_iter().next().unwrap_or_default();
            Some(format!("{path}{}", first.get(1..).unwrap_or("")))
        }
        _ => Some(path.to_string()),
    }
}

/// The OK action (Godot's `_action_pressed`).
fn action(registry: &mut Registry, d: Entity, cause: u32) {
    let Ok(fd) = check(registry, d) else { return };
    let p = parts_of(registry, d);
    let dir = current_dir(registry, d);
    if fd.file_mode == FILE_MODE_OPEN_FILES {
        let picked: Vec<String> = selection(registry, &p)
            .into_iter()
            .map(|(n, _)| fs::absolute(&dir, &n))
            .collect();
        if !picked.is_empty() {
            done(registry, d, "files_selected", &picked.join("\n"), cause);
        }
        return;
    }
    let file_text = current_file(registry, d);
    let f = fs::absolute(&dir, &file_text);
    let mode = fd.file_mode;
    if matches!(mode, FILE_MODE_OPEN_ANY | FILE_MODE_OPEN_FILE) && fs::is_file(&f) {
        done(registry, d, "file_selected", &f, cause);
    } else if matches!(mode, FILE_MODE_OPEN_ANY | FILE_MODE_OPEN_DIR) {
        let mut path = dir.clone();
        if let Some((name, true)) = selection(registry, &p).into_iter().next() {
            path = fs::absolute(&dir, &name);
        }
        done(registry, d, "dir_selected", &path, cause);
    }
    if mode != FILE_MODE_SAVE_FILE {
        return;
    }
    let filters = lines(&blob(registry, d, FILTERS_BLOB));
    let checked = validated(&filters, selected_filter(registry, &p), &f);
    if let Some(v) = &checked
        && *v != f
        && let Some(name) = std::path::Path::new(v).file_name()
    {
        let _ = set_current_file(registry, d, &name.to_string_lossy());
    }
    let empty = file_text.trim().is_empty() || file_text.trim().ends_with(['/', '\\']);
    match checked {
        Some(_) if empty => popup_child(registry, p.invalid),
        None => popup_child(registry, p.invalid),
        Some(f) if fd.customization & CUSTOMIZE_OVERWRITE_WARNING != 0 && fs::is_file(&f) => {
            if let Some(c) = p.confirm_save {
                let overwrite = msg("ui.file_dialog.overwrite");
                set_text(registry, c, overwrite.with(args! { file: f.as_str() }));
            }
            popup_child(registry, p.confirm_save);
        }
        Some(f) => done(registry, d, "file_selected", &f, cause),
    }
}

fn popup_child(registry: &mut Registry, c: Option<Entity>) {
    if let Some(c) = c {
        let _ = popup_centered(registry, c, [250.0, 80.0]);
    }
}

/// An item of the file list was activated (Godot's `_file_list_item_activated`): a folder opens,
/// a file runs the OK action.
fn activated(registry: &mut Registry, d: Entity, it: Entity, cause: u32) {
    let (name, dir) = entry_of(registry, it);
    if dir {
        if set_current_dir(registry, d, &name).is_ok() {
            clear_file_unless_saving(registry, d);
        }
    } else {
        action(registry, d, cause);
    }
}

/// The filter changed: a specific filter rewrites the file name's extension (Godot's
/// `update_file_name`).
fn update_file_name(registry: &mut Registry, d: Entity) {
    let p = parts_of(registry, d);
    let filters = lines(&blob(registry, d, FILTERS_BLOB));
    let n = filters.len() as i32 + 1 + (filters.len() > 1) as i32;
    let mut idx = selected_filter(registry, &p) - 1;
    if !((idx == -1 && n == 2) || (n > 2 && idx >= 0 && idx < n - 2)) {
        return;
    }
    idx = idx.max(0);
    let ext = patterns_of(&filters[idx as usize])[0]
        .rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_lowercase());
    let file = current_file(registry, d);
    let base = file.rsplit_once('.').map_or(&file[..], |(b, _)| b);
    let _ = set_current_file(registry, d, &format!("{base}.{ext}"));
}

fn history(registry: &mut Registry, d: Entity) -> Vec<String> {
    lines(&blob(registry, d, HISTORY_BLOB))
}

/// Moves `by` steps in dialog `d`'s history (Godot's `_go_back` and `_go_forward`).
fn go(registry: &mut Registry, d: Entity, by: i32) {
    let h = history(registry, d);
    let pos = state(registry, d).history_pos + by;
    if pos < 0 || pos >= h.len() as i32 {
        return;
    }
    set_state(registry, d, |s| s.history_pos = pos);
    set_blob(registry, d, CURRENT_DIR_BLOB, &h[pos as usize]);
}

fn go_up(registry: &mut Registry, d: Entity) {
    let _ = set_current_dir(registry, d, "..");
}

fn toggle_favorite(registry: &mut Registry, d: Entity) {
    let dir = format!("{}/", current_dir(registry, d).trim_end_matches('/'));
    let mut all = favorite_dirs(registry);
    match all.iter().position(|f| *f == dir) {
        Some(i) => {
            all.remove(i);
        }
        None => all.push(dir),
    }
    set_favorite_dirs(registry, &all);
}

/// Swaps the current favourite with its neighbour `by` away (Godot's `_favorite_move_up` and
/// `_favorite_move_down`).
fn move_favorite(registry: &mut Registry, d: Entity, by: i32) {
    let Some(list) = parts_of(registry, d).favorites else {
        return;
    };
    let items = item_list::list_items(registry, list);
    let current = registry
        .get::<item_list::UiItemListState>(list)
        .and_then(|s| s.current);
    let Some(x) = current.and_then(|c| items.iter().position(|&i| i == c)) else {
        return;
    };
    let y = x as i32 + by;
    if y < 0 || y >= items.len() as i32 {
        return;
    }
    let (a, b) = (
        blob(registry, items[x], TOOLTIP_BLOB),
        blob(registry, items[y as usize], TOOLTIP_BLOB),
    );
    let mut all = favorite_dirs(registry);
    if let (Some(i), Some(j)) = (
        all.iter().position(|f| *f == a),
        all.iter().position(|f| *f == b),
    ) {
        all.swap(i, j);
        set_favorite_dirs(registry, &all);
    }
}

fn make_dir_confirm(registry: &mut Registry, d: Entity) {
    let p = parts_of(registry, d);
    let Some(name_edit) = p.make_dir_name else {
        return;
    };
    let name = text::text(registry, name_edit).trim().to_string();
    let dir = current_dir(registry, d);
    let new = fs::absolute(&dir, &name);
    if !name.is_empty() && fs::create_dir(&new).is_ok() {
        let _ = set_current_dir(registry, d, &new);
    } else {
        popup_child(registry, p.make_dir_error);
    }
    set_text(registry, name_edit, "");
}

/// Applies the events dialogs' parts emitted since the last frame.
fn react(registry: &mut Registry) {
    let mut kept = DIALOG_EVENTS.take(registry).unwrap_or_default();
    let mut cursor = kept.0.take().unwrap_or_else(|| events::cursor(registry));
    let read = events::read(registry, &mut cursor).unwrap_or_default();
    kept.0 = Some(cursor);
    DIALOG_EVENTS.put(registry, kept);
    let dialogs: Vec<(Entity, UiFileDialogParts)> = all::<UiFileDialogParts>(registry);
    if dialogs.is_empty() {
        return;
    }
    for (ev, payload) in read {
        let Some(src) = ev.source.filter(|&s| registry.contains(s)) else {
            continue;
        };
        let kind = registry
            .symbol_name(Symbol(ev.kind))
            .unwrap_or("")
            .to_string();
        let text = String::from_utf8_lossy(&payload).into_owned();
        let sort_menu = |w: &Registry, p: &UiFileDialogParts| {
            p.sort
                .and_then(|s| w.get::<UiMenuButton>(s))
                .and_then(|m| m.popup)
        };
        let Some(&(d, p)) = dialogs.iter().find(|(d, p)| {
            *d == src
                || sort_menu(registry, p) == Some(src)
                || [
                    p.back,
                    p.forward,
                    p.up,
                    p.path,
                    p.refresh,
                    p.favorite,
                    p.new_folder,
                    p.favorites,
                    p.favorite_up,
                    p.favorite_down,
                    p.recents,
                    p.hidden,
                    p.thumbnails,
                    p.list,
                    p.find,
                    p.files,
                    p.filename_filter,
                    p.filename,
                    p.filter,
                    p.confirm_save,
                    p.make_dir,
                    p.make_dir_name,
                ]
                .contains(&Some(src))
        }) else {
            continue;
        };
        if !registry.contains(d) {
            continue;
        }
        let is = |e: Option<Entity>| e == Some(src);
        let c = ev.cause;
        match kind.as_str() {
            "confirmed" if src == d => action(registry, d, c),
            "canceled" if src == d => {
                let _ = set_current_file(registry, d, "");
            }
            "confirmed" if is(p.confirm_save) => {
                let f = current_path(registry, d);
                done(registry, d, "file_selected", &f, c);
            }
            "confirmed" if is(p.make_dir) => make_dir_confirm(registry, d),
            "text_submitted" if is(p.make_dir_name) => {
                if let Some(m) = p.make_dir {
                    let _ = hide_window(registry, m);
                }
                make_dir_confirm(registry, d);
            }
            "pressed" if is(p.back) => go(registry, d, -1),
            "pressed" if is(p.forward) => go(registry, d, 1),
            "pressed" if is(p.up) => go_up(registry, d),
            "pressed" if is(p.refresh) => invalidate(registry, d),
            "pressed" if is(p.favorite) => toggle_favorite(registry, d),
            "pressed" if is(p.favorite_up) => move_favorite(registry, d, -1),
            "pressed" if is(p.favorite_down) => move_favorite(registry, d, 1),
            "pressed" if is(p.new_folder) => {
                popup_child(registry, p.make_dir);
                if let Some(n) = p.make_dir_name {
                    let _ = grab_focus(registry, n);
                }
            }
            "toggled" if is(p.hidden) => edit(registry, d, |f| f.show_hidden = ev.i[0] != 0),
            "toggled" if is(p.find) => edit(registry, d, |f| f.show_filename_filter = ev.i[0] != 0),
            "pressed" if is(p.thumbnails) => {
                edit(registry, d, |f| f.display_mode = DISPLAY_THUMBNAILS)
            }
            "pressed" if is(p.list) => edit(registry, d, |f| f.display_mode = DISPLAY_LIST),
            "id_pressed" if sort_menu(registry, &p) == Some(src) => {
                edit(registry, d, |f| f.sort = ev.i[0].clamp(0, 5) as u8);
            }
            "item_selected" | "multi_selected" if is(p.files) => {
                if let Some(it) = ev.item.filter(|_| kind == "item_selected" || ev.i[1] == 1) {
                    file_selected(registry, d, it);
                }
            }
            "item_activated" if is(p.files) => {
                if let Some(it) = ev.item {
                    activated(registry, d, it, c);
                }
            }
            "empty_clicked" if is(p.files) && ev.i[1] == 1 => deselect_all(registry, d),
            "item_selected" if is(p.favorites) || is(p.recents) => {
                if let Some(it) = ev.item {
                    let dir = blob(registry, it, TOOLTIP_BLOB);
                    let _ = set_current_dir(registry, d, &dir);
                }
            }
            "item_selected" if is(p.filter) => update_file_name(registry, d),
            "text_submitted" if is(p.path) => dir_submitted(registry, d, &text),
            "text_submitted" if is(p.filename) => action(registry, d, c),
            "text_changed" if is(p.filename_filter) => {
                let _ = set_filename_filter_by(registry, d, &text, c);
                set_state(registry, d, |s| s.select_first = true);
            }
            "text_submitted" if is(p.filename_filter) => {
                if let Some((name, _)) = selection(registry, &p).into_iter().next() {
                    let _ = set_current_file(registry, d, &name);
                    action(registry, d, c);
                }
            }
            _ => {}
        }
    }
}

fn edit(registry: &mut Registry, d: Entity, f: impl FnOnce(&mut UiFileDialog)) {
    if let Some(mut fd) = registry.get::<UiFileDialog>(d).copied() {
        f(&mut fd);
        if registry.get::<UiFileDialog>(d) != Some(&fd) {
            registry.insert(d, (fd,));
        }
    }
}

fn set_shown(registry: &mut Registry, e: Entity, on: bool) {
    if let Some(&c) = registry.get::<UiCanvas>(e).filter(|c| c.visible != on) {
        registry.insert(e, (UiCanvas { visible: on, ..c },));
    }
}

fn set_toggle(registry: &mut Registry, e: Option<Entity>, on: bool) {
    if let Some(e) = e {
        button::set_pressed_silent(registry, e, on);
    }
}

fn set_disabled(registry: &mut Registry, e: Option<Entity>, on: bool) {
    if let Some(e) = e.filter(|&e| {
        registry
            .get::<UiPressable>(e)
            .is_some_and(|b| b.disabled != on)
    }) {
        button::set_disabled(registry, e, on);
    }
}

/// Before each layout: applies the parts' events and native answers, keeps the folder valid
/// and in the history, lists again what changed and keeps the tools in line with the state.
pub(crate) fn sync(registry: &mut Registry) {
    react(registry);
    let file_dialog_child = registry.intern("file_dialog_child").0;
    for (c, _) in all::<dialog::UiDialog>(registry) {
        let owner = registry
            .get::<UiPart>(c)
            .filter(|p| p.part == file_dialog_child)
            .and_then(|p| p.owner);
        if owner.is_some_and(|o| !registry.contains(o)) {
            registry.despawn(c);
        }
    }
    // shortcut: every file dialog is visited each frame; follow change logs when they are many.
    for (d, _) in all::<UiFileDialog>(registry) {
        if !is_file_dialog(registry, d) {
            continue;
        }
        let Some(p) = ensure_parts(registry, d) else {
            continue;
        };
        native_answer(registry, d);
        keep(registry, d, &p);
    }
}

/// Keeps file dialog `d`'s folder, history, lists and tools in line with its state.
fn keep(registry: &mut Registry, d: Entity, p: &UiFileDialogParts) {
    let fd = *registry.get::<UiFileDialog>(d).unwrap();
    // The folder, when it changed or is listed again: a missing one, or one outside the
    // root, falls back.
    let mut dir = current_dir(registry, d);
    let r = root(registry, d);
    let st = state(registry, d);
    let fresh = st.dir != key(&dir) || st.listed == 0;
    let outside = !r.is_empty() && !std::path::Path::new(&dir).starts_with(&r);
    if fresh && (!fs::is_dir(&dir) || outside) {
        let h = history(registry, d);
        let pos = state(registry, d).history_pos;
        dir = h
            .get(pos.max(0) as usize)
            .filter(|h| fs::is_dir(h))
            .cloned()
            .unwrap_or_else(|| {
                if r.is_empty() {
                    fs::working_dir()
                } else {
                    r.clone()
                }
            });
        set_blob(registry, d, CURRENT_DIR_BLOB, &dir);
    }
    let mut h = history(registry, d);
    let pos = state(registry, d).history_pos;
    if pos < 0 || h.get(pos as usize) != Some(&dir) {
        h.truncate((pos + 1).max(0) as usize);
        h.push(dir.clone());
        set_blob(registry, d, HISTORY_BLOB, &h.join("\n"));
        set_state(registry, d, |s| s.history_pos = h.len() as i32 - 1);
    }
    let pos = state(registry, d).history_pos;
    set_disabled(registry, p.back, pos <= 0);
    set_disabled(registry, p.forward, pos >= h.len() as i32 - 1);

    // The path field shows the folder, under the root.
    let dir_key = key(&dir);
    if state(registry, d).dir != dir_key {
        if let Some(path) = p.path {
            let shown = dir.strip_prefix(&r).filter(|_| !r.is_empty());
            let shown = shown.map_or(dir.clone(), |s| s.trim_start_matches('/').to_string());
            set_text(registry, path, &shown);
        }
        set_state(registry, d, |s| s.dir = dir_key);
    }

    // Filters.
    let filters = blob(registry, d, FILTERS_BLOB);
    let filters_key = key(&filters);
    if state(registry, d).filters != filters_key
        && let Some(f) = p.filter
    {
        update_filters(registry, f, &lines(&filters));
        set_state(registry, d, |s| s.filters = filters_key);
    }

    // The filename filter field and its row.
    if !fd.show_filename_filter {
        let _ = set_filename_filter(registry, d, "");
    }
    let name_filter = blob(registry, d, FILENAME_FILTER_BLOB);
    if let Some(ff) = p.filename_filter
        && text::text(registry, ff) != name_filter
    {
        set_text(registry, ff, &name_filter);
    }

    // The file list.
    if let Some(files) = p.files {
        let mode = if fd.file_mode == FILE_MODE_OPEN_FILES {
            item_list::LIST_SELECT_MULTI
        } else {
            item_list::LIST_SELECT_SINGLE
        };
        if let Some(l) = registry.get_mut::<UiItemList>(files)
            && l.select_mode != mode
        {
            l.select_mode = mode;
        }
    }
    let selected = selected_filter(registry, p);
    let listed = key((
        &dir,
        &filters,
        &name_filter,
        selected,
        (fd.show_hidden, fd.sort, fd.display_mode, fd.file_mode),
    ));
    if state(registry, d).listed != listed {
        update_file_list(registry, d, &fd, p);
        set_state(registry, d, |s| s.listed = listed);
    }
    if state(registry, d).select_first {
        set_state(registry, d, |s| s.select_first = false);
        select_first(registry, d, p);
    }
    let (favs, recents) = (favorite_dirs(registry), recent_dirs(registry));
    if state(registry, d).places != key((&dir, &favs, &recents, &r)) {
        update_places(registry, d, p);
        let (favs, recents) = (favorite_dirs(registry), recent_dirs(registry));
        let places = key((&dir, &favs, &recents, &r));
        set_state(registry, d, |s| s.places = places);
    }

    // The tools.
    let on = |bit| fd.customization & bit != 0;
    let fav_dir = format!("{}/", dir.trim_end_matches('/'));
    set_toggle(registry, p.favorite, favs.contains(&fav_dir));
    set_toggle(registry, p.hidden, fd.show_hidden);
    set_toggle(registry, p.find, fd.show_filename_filter);
    set_toggle(
        registry,
        p.thumbnails,
        fd.display_mode == DISPLAY_THUMBNAILS,
    );
    set_toggle(registry, p.list, fd.display_mode == DISPLAY_LIST);
    if let Some(m) = p
        .sort
        .and_then(|s| registry.get::<UiMenuButton>(s))
        .and_then(|m| m.popup)
    {
        for (x, it) in menu::menu_items(registry, m).into_iter().enumerate() {
            if let Some(mi) = registry.get_mut::<UiMenuItem>(it)
                && mi.checked != (x == fd.sort as usize)
            {
                mi.checked = x == fd.sort as usize;
            }
        }
    }
    let can_create = on(CUSTOMIZE_CREATE_FOLDER)
        && !matches!(fd.file_mode, FILE_MODE_OPEN_FILE | FILE_MODE_OPEN_FILES);
    for (e, shown) in [
        (p.new_folder, can_create),
        (p.hidden, on(CUSTOMIZE_HIDDEN_FILES)),
        (p.thumbnails, on(CUSTOMIZE_LAYOUT)),
        (p.list, on(CUSTOMIZE_LAYOUT)),
        (p.find, on(CUSTOMIZE_FILE_FILTER)),
        (p.sort, on(CUSTOMIZE_FILE_SORT)),
        (p.favorite, on(CUSTOMIZE_FAVORITES)),
        (p.favorites_box, on(CUSTOMIZE_FAVORITES)),
        (p.recents_box, on(CUSTOMIZE_RECENT)),
        (p.filename_filter_row, fd.show_filename_filter),
        (p.file_row, fd.file_mode != FILE_MODE_OPEN_DIR),
    ] {
        if let Some(e) = e {
            set_shown(registry, e, shown);
        }
    }
    let fav_current = p.favorites.and_then(|l| {
        registry
            .get::<item_list::UiItemListState>(l)
            .map(|s| (l, s.current))
    });
    if let Some((l, current)) = fav_current {
        let items = item_list::list_items(registry, l);
        let x = current.and_then(|c| items.iter().position(|&i| i == c));
        set_disabled(registry, p.favorite_up, x.is_none_or(|x| x < 1));
        set_disabled(
            registry,
            p.favorite_down,
            x.is_none_or(|x| x + 1 >= items.len()),
        );
    }

    // OK: its text follows the selection, and it is disabled where Godot disables it.
    let sel = selection(registry, p);
    let mode = fd.file_mode;
    let ok_text = match (mode, sel.first()) {
        (FILE_MODE_SAVE_FILE, _) => "ui.file_dialog.ok.save",
        (FILE_MODE_OPEN_DIR | FILE_MODE_OPEN_ANY, Some((_, true))) => {
            "ui.file_dialog.ok.select_this"
        }
        (FILE_MODE_OPEN_DIR, _) => "ui.file_dialog.ok.select_current",
        _ => "ui.file_dialog.ok.open",
    };
    let disabled = match mode {
        FILE_MODE_OPEN_ANY | FILE_MODE_SAVE_FILE => false,
        _ if sel.is_empty() => mode != FILE_MODE_OPEN_DIR,
        _ => sel.iter().any(|(_, dir)| {
            (matches!(mode, FILE_MODE_OPEN_FILE | FILE_MODE_OPEN_FILES) && *dir)
                || (mode == FILE_MODE_OPEN_DIR && !*dir)
        }),
    };
    if let Some(ok) = dialog::dialog_ok_button(registry, d) {
        set_text(registry, ok, msg(ok_text));
        set_disabled(registry, Some(ok), disabled);
    }
}

/// Window `w` is being shown: a file dialog starts a fresh history at its folder, focuses the
/// file name field (saving) or the file list, and in folder mode deselects (Godot's
/// `_post_popup`).
pub(crate) fn shown(registry: &mut Registry, w: Entity) {
    let Ok(fd) = check(registry, w) else { return };
    let Some(p) = ensure_parts(registry, w) else {
        return;
    };
    set_icons(registry, w);
    set_blob(registry, w, HISTORY_BLOB, "");
    set_state(registry, w, |s| s.history_pos = -1);
    let target = if fd.file_mode == FILE_MODE_SAVE_FILE {
        p.filename
    } else {
        p.files
    };
    if let Some(t) = target {
        let _ = grab_focus(registry, t);
    }
    if fd.file_mode == FILE_MODE_OPEN_DIR {
        deselect_all(registry, w);
    }
}

/// Window `w` is about to be shown: a file dialog with `use_native`, no options and a platform
/// dialog asks the OS instead and stays hidden. Returns whether it did.
pub(crate) fn popup_native(registry: &mut Registry, w: Entity) -> bool {
    let Ok(fd) = check(registry, w) else {
        return false;
    };
    if !fd.use_native {
        return false;
    }
    let Some(p) = ensure_parts(registry, w) else {
        return false;
    };
    let Some(services) = luna_platform_module::services(registry) else {
        return false;
    };
    if has_options(registry, &p) {
        return false;
    }
    let filters = lines(&blob(registry, w, FILTERS_BLOB))
        .into_iter()
        .map(|f| {
            let pats = patterns_of(&f);
            let name = f.split(';').nth(1).map(str::trim).filter(|n| !n.is_empty());
            let name = name.map_or_else(|| pats.join(", "), String::from);
            let exts = pats
                .iter()
                .filter_map(|p| p.strip_prefix("*."))
                .map(String::from);
            (name, exts.collect())
        })
        .collect();
    let request = FileDialogRequest {
        title: text::message(
            registry,
            TITLES[fd.file_mode.min(4) as usize],
            Default::default(),
        ),
        dir: current_dir(registry, w),
        file: current_file(registry, w),
        mode: fd.file_mode,
        filters,
    };
    if !services.show_file_dialog(request) {
        return false;
    }
    set_state(registry, w, |s| s.native = true);
    let s = UiWindowState {
        pending: 0,
        ..window_state(registry, w)
    };
    set_window_state(registry, w, s);
    if let Some(&c) = registry.get::<UiCanvas>(w) {
        registry.insert(
            w,
            (UiCanvas {
                visible: false,
                ..c
            },),
        );
    }
    true
}

/// The native dialog of `d` answered: the events Godot's native callback emits.
fn native_answer(registry: &mut Registry, d: Entity) {
    if !state(registry, d).native {
        return;
    }
    let Some(services) = luna_platform_module::services(registry) else {
        return;
    };
    let Some(answer) = services.take_file_dialog_answer() else {
        return;
    };
    set_state(registry, d, |s| s.native = false);
    let cause = events::CAUSE_API;
    let Some(files) = answer else {
        let _ = set_current_file(registry, d, "");
        emit(registry, d, "canceled", "", cause);
        return;
    };
    let Some(f) = files.first().cloned() else {
        return;
    };
    let path = std::path::Path::new(&f);
    if let Some(dir) = path.parent() {
        let _ = set_current_dir(registry, d, &dir.to_string_lossy());
    }
    let name = path
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let _ = set_current_file(registry, d, &name);
    let mode = check(registry, d).map_or(0, |f| f.file_mode);
    match mode {
        FILE_MODE_OPEN_FILES => emit(registry, d, "files_selected", &files.join("\n"), cause),
        FILE_MODE_SAVE_FILE => {
            let p = parts_of(registry, d);
            let filters = lines(&blob(registry, d, FILTERS_BLOB));
            let f = validated(&filters, selected_filter(registry, &p), &f).unwrap_or(f);
            emit(registry, d, "file_selected", &f, cause);
        }
        FILE_MODE_OPEN_FILE | FILE_MODE_OPEN_ANY if fs::is_file(&f) => {
            emit(registry, d, "file_selected", &f, cause)
        }
        FILE_MODE_OPEN_DIR | FILE_MODE_OPEN_ANY => emit(registry, d, "dir_selected", &f, cause),
        _ => {}
    }
}

/// The file dialog's shortcuts, while one holds the window focus (Godot's `shortcut_input`):
/// up one level, refresh, show hidden files, find (the file name filter) and focus the path.
pub(crate) fn shortcut(
    registry: &mut Registry,
    r: &InputEvent,
    is: &mut dyn FnMut(&mut Registry, &str) -> bool,
) -> bool {
    if r.flags & INPUT_PRESSED == 0 || r.flags & INPUT_REPEAT != 0 {
        return false;
    }
    let Some(d) = focused_window(registry).filter(|&d| is_file_dialog(registry, d)) else {
        return false;
    };
    let p = parts_of(registry, d);
    if is(registry, "ui_filedialog_up_one_level") {
        go_up(registry, d);
        clear_file_unless_saving(registry, d);
    } else if is(registry, "ui_filedialog_refresh") {
        invalidate(registry, d);
    } else if is(registry, "ui_filedialog_show_hidden") {
        edit(registry, d, |f| f.show_hidden = !f.show_hidden);
    } else if is(registry, "ui_filedialog_find") {
        edit(registry, d, |f| {
            f.show_filename_filter = !f.show_filename_filter
        });
    } else if is(registry, "ui_filedialog_focus_path") {
        if let Some(path) = p.path {
            let _ = grab_focus(registry, path);
            line_edit::select_all(registry, path);
        }
    } else {
        return false;
    }
    true
}
