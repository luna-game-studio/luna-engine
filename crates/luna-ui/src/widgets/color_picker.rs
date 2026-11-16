//! The colour editor: the colour picker (`color_picker`, Godot's ColorPicker), its swatches
//! (`UiColorSwatch`), the eyedropper and the colour picker button (`color_picker_button`, Godot's
//! ColorPickerButton).
//!
//! A picker is built from ordinary widgets, its parts (`UiColorPickerParts`): the shape's
//! controls, a row with the eyedropper button, the sample and the shape menu, the mode buttons
//! and menu, a grid of label, slider and spin box per channel (three of the mode, intensity,
//! alpha), the hex field and the swatch lists. `luna.ui` reads the events of those parts from the
//! `UiEvent` channel after routing and before each layout, edits the colour, and emits the
//! picker's `color_changed` (`f` the colour), `preset_added` and `preset_removed`. A raw write
//! of `UiColorPicker::color` is Godot's `set_pick_color`: the controls follow, nothing is
//! emitted. Shapes, sliders' gradients, the sample and swatches draw through their `draw` blobs,
//! written after layout.

use luna_ecs::{Entity, EventCursor, Registry, component};
use luna_i18n::{args, msg};
use luna_platform_module::{INPUT_KEY, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, InputEvent};

use super::color::*;
use super::{button, line_edit, menu, menu_button, range, spin_box};
use crate::draw::{DrawList, UiTexture, set_draw};
use crate::events::{CAUSE_API, Received};
use crate::style::{DATA_CONSTANT, DATA_ICON, DATA_STYLEBOX, StyleBox, ThemeValue, resolve};
use crate::text::{TEXT_BLOB, UiLabel};
use crate::*;

/// `UiColorPicker::mode` values (Godot's `ColorModeType`).
pub const MODE_RGB: u8 = 0;
pub const MODE_HSV: u8 = 1;
pub const MODE_LINEAR: u8 = 2;
pub const MODE_OKHSL: u8 = 3;

/// `UiColorPicker::shape` values (Godot's `PickerShapeType`).
pub const SHAPE_HSV_RECTANGLE: u8 = 0;
pub const SHAPE_HSV_WHEEL: u8 = 1;
pub const SHAPE_VHS_CIRCLE: u8 = 2;
pub const SHAPE_OKHSL_CIRCLE: u8 = 3;
pub const SHAPE_NONE: u8 = 4;
pub const SHAPE_OK_HS_RECTANGLE: u8 = 5;
pub const SHAPE_OK_HL_RECTANGLE: u8 = 6;

/// A picker's swatches and recent colours: `[f32; 4]` records, oldest first.
pub const PRESETS_BLOB: &str = "luna-ui::presets";
pub const RECENT_PRESETS_BLOB: &str = "luna-ui::recent_presets";
/// The frame an eyedropper samples: RGBA8 rows, top down, `UiColorEyedropper::size` pixels.
pub const CAPTURE_BLOB: &str = "luna-ui::capture";

/// Godot's `PRESET_COLUMN_COUNT`, also the most recent colours kept.
const PRESET_COLUMNS: usize = 9;
/// Godot's `WHEEL_RADIUS`: the ring's inner radius as a share of the wheel's size.
const WHEEL_RADIUS: f32 = 0.42;
/// Godot's `CURSOR_CROSS`.
const CURSOR_CROSS: u8 = 3;
/// The messages naming the modes, by `MODE_*`.
const MODE_NAMES: [&str; 4] = [
    "ui.color_picker.mode.rgb",
    "ui.color_picker.mode.hsv",
    "ui.color_picker.mode.linear",
    "ui.color_picker.mode.okhsl",
];
/// The messages naming the shapes, in the shape menu's order.
const SHAPE_NAMES: [&str; 6] = [
    "ui.color_picker.shape.hsv_rectangle",
    "ui.color_picker.shape.hsv_wheel",
    "ui.color_picker.shape.vhs_circle",
    "ui.color_picker.shape.okhsl_circle",
    "ui.color_picker.shape.ok_hs_rectangle",
    "ui.color_picker.shape.ok_hl_rectangle",
];
/// Per mode, the messages labelling the three channel sliders.
const LABELS: [[&str; 3]; 4] = [
    [
        "ui.color_picker.letter.r",
        "ui.color_picker.letter.g",
        "ui.color_picker.letter.b",
    ],
    [
        "ui.color_picker.letter.h",
        "ui.color_picker.letter.s",
        "ui.color_picker.letter.v",
    ],
    [
        "ui.color_picker.letter.r",
        "ui.color_picker.letter.g",
        "ui.color_picker.letter.b",
    ],
    [
        "ui.color_picker.letter.h",
        "ui.color_picker.letter.s",
        "ui.color_picker.letter.l",
    ],
];
/// The id of the mode menu's "Colorized Sliders" item (Godot's `MODE_MAX`).
const COLORIZE_ID: i64 = 4;

component! {
    /// A colour picker: its colour (may be overbright), the old colour shown beside it with
    /// `display_old_color`, the slider mode (`MODE_*`) and shape (`SHAPE_*`), and Godot's
    /// toggles.
    pub struct UiColorPicker {
        #[color(srgb)] pub color: [f32; 4],
        #[color(srgb)] pub old_color: [f32; 4],
        pub mode: u8,
        pub shape: u8,
        pub edit_alpha: bool,
        pub edit_intensity: bool,
        pub deferred_mode: bool,
        pub can_add_swatches: bool,
        pub sampler_visible: bool,
        pub color_modes_visible: bool,
        pub sliders_visible: bool,
        pub hex_visible: bool,
        pub presets_visible: bool,
        pub colorize_sliders: bool,
        pub display_old_color: bool,
    }
}

impl Default for UiColorPicker {
    fn default() -> Self {
        UiColorPicker {
            color: [1.0; 4],
            old_color: [0.0, 0.0, 0.0, 1.0],
            mode: MODE_RGB,
            shape: SHAPE_HSV_RECTANGLE,
            edit_alpha: true,
            edit_intensity: true,
            deferred_mode: false,
            can_add_swatches: true,
            sampler_visible: true,
            color_modes_visible: true,
            sliders_visible: true,
            hex_visible: true,
            presets_visible: true,
            colorize_sliders: true,
            display_old_color: false,
        }
    }
}

component! {
    /// Written by `luna.ui`: the colour the controls show (`shown`; a different
    /// `UiColorPicker::color` was written from outside), its normalised part and intensity in
    /// stops, the HSV and OKHSL kept so hue survives grey, the hue and saturation each mode keeps
    /// (HSV, OKHSL), the colour before the eyedropper, the key repeat factor, which shape control
    /// is dragged (1 main, 2 bar), and the mode and shape the parts were built for.
    #[derive(Default)]
    pub struct UiColorPickerState {
        pub shown: [f32; 4],
        pub normalized: [f32; 4],
        pub pre_pick: [f32; 4],
        pub hsv: [f32; 3],
        pub okhsl: [f32; 3],
        pub cached: [f32; 4],
        pub intensity: f32,
        pub echo: f32,
        pub dragging: u8,
        pub built_mode: u8,
        pub built_shape: u8,
        pub spinning: bool,
        pub slider_drag: bool,
        pub cursor_editing: bool,
        pub wheel_square: bool,
        pub picking: bool,
        pub text_changed: bool,
        pub built: bool,
        pub styled: bool,
        pub colorized: bool,
    }
}

component! {
    /// The controls a colour picker is built from, made by `luna.ui` before its first layout:
    /// the shape's `main` control and side `bar`, the rows and their buttons, the slider grid
    /// (`labels`, `slider`, `spin` per row: three of the mode, intensity, alpha), the hex field, the
    /// swatch lists, the open eyedropper popup and the empty `track` box of colorized sliders.
    #[derive(Default)]
    pub struct UiColorPickerParts {
        pub margin: Option<Entity>,
        pub shape_box: Option<Entity>,
        pub main: Option<Entity>,
        pub bar: Option<Entity>,
        pub sample_row: Option<Entity>,
        pub pick: Option<Entity>,
        pub sample: Option<Entity>,
        pub shape_button: Option<Entity>,
        pub mode_row: Option<Entity>,
        pub mode_button: Option<Entity>,
        pub sliders: Option<Entity>,
        pub hex_row: Option<Entity>,
        pub hex_label: Option<Entity>,
        pub hex_type: Option<Entity>,
        pub hex: Option<Entity>,
        pub hex_copy: Option<Entity>,
        pub swatches: Option<Entity>,
        pub presets_toggle: Option<Entity>,
        pub presets: Option<Entity>,
        pub add_preset: Option<Entity>,
        pub recent_toggle: Option<Entity>,
        pub recents: Option<Entity>,
        pub eyedropper: Option<Entity>,
        pub track: Option<Entity>,
        pub modes: [Option<Entity>; 3],
        pub labels: [Option<Entity>; 5],
        pub slider: [Option<Entity>; 5],
        pub spin: [Option<Entity>; 5],
    }
}

component! {
    /// A swatch button of a picker's swatches (or, `recent`, its recent colours): pressing it
    /// picks `color`.
    #[derive(Default)]
    pub struct UiColorSwatch {
        pub picker: Option<Entity>,
        #[color(srgb)] pub color: [f32; 4],
        pub recent: bool,
    }
}

component! {
    /// The eyedropper's full-screen node: it samples `CAPTURE_BLOB` (`size` pixels) for
    /// `picker` under the pointer.
    #[derive(Default)]
    pub struct UiColorEyedropper { pub picker: Option<Entity>, pub size: [u32; 2] }
}

component! {
    /// A colour picker button: its colour, the picker's alpha and intensity toggles, and its
    /// popup and picker once made (on the first press). `luna.ui` writes `shown` (the colour
    /// the picker was last given) and `placing` (the popup waits for its rect).
    pub struct UiColorPickerButton {
        pub popup: Option<Entity>,
        pub picker: Option<Entity>,
        #[color(srgb)] pub color: [f32; 4],
        pub shown: [f32; 4],
        pub edit_alpha: bool,
        pub edit_intensity: bool,
        pub placing: bool,
    }
}

impl Default for UiColorPickerButton {
    fn default() -> Self {
        UiColorPickerButton {
            popup: None,
            picker: None,
            color: [0.0, 0.0, 0.0, 1.0],
            shown: [0.0, 0.0, 0.0, 1.0],
            edit_alpha: true,
            edit_intensity: true,
            placing: false,
        }
    }
}

component! {
    /// Input of the `luna.ui.color_picker.v1` preset entries.
    #[derive(Default)]
    pub struct ColorPickerColor { pub picker: Option<Entity>, #[color(srgb)] pub color: [f32; 4] }
}

component! {
    /// Input of `luna.ui.color_picker.v1` `button_picker`.
    #[derive(Default)]
    pub struct ColorPickerNode { pub node: Option<Entity> }
}

component! {
    /// Output of `luna.ui.color_picker.v1` `button_picker`.
    #[derive(Default)]
    pub struct ColorPickerOf { pub picker: Option<Entity>, pub popup: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.color_picker.v1` preset entries.
    #[derive(Default)]
    pub struct ColorPickerDone {}
}

luna_app::api! {
    /// Typed calls into `luna.ui.color_picker.v1`: swatches and the button's picker from any
    /// module.
    pub mod color_picker_api = "luna.ui.color_picker.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn add_preset(ColorPickerColor) -> ColorPickerDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn erase_preset(ColorPickerColor) -> ColorPickerDone;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn add_recent_preset(ColorPickerColor) -> ColorPickerDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn erase_recent_preset(ColorPickerColor) -> ColorPickerDone;
        4 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn button_picker(ColorPickerNode) -> ColorPickerOf;
    }
}

/// Provides `luna.ui.color_picker.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(color_picker_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, WRONG_PHASE};
    if call.entry == 4 {
        let Ok(i) = call.input::<ColorPickerNode>() else {
            return INVALID;
        };
        let Some(w) = call.registry.write() else {
            return WRONG_PHASE;
        };
        let Some(b) = i.node.filter(|&b| w.contains(b)) else {
            return NOT_FOUND;
        };
        return match button_picker(w, b) {
            Ok((picker, popup)) => call.output(&ColorPickerOf {
                picker: Some(picker),
                popup: Some(popup),
            }),
            Err(_) => NOT_FOUND,
        };
    }
    let Ok(i) = call.input::<ColorPickerColor>() else {
        return INVALID;
    };
    let Some(w) = call.registry.write() else {
        return WRONG_PHASE;
    };
    let Some(p) = i.picker.filter(|&p| w.contains(p)) else {
        return NOT_FOUND;
    };
    let done = match call.entry {
        0 => add_preset(w, p, i.color),
        1 => erase_preset(w, p, i.color),
        2 => add_recent_preset(w, p, i.color),
        _ => erase_recent_preset(w, p, i.color),
    };
    match done {
        Ok(()) => call.output(&ColorPickerDone {}),
        Err(_) => NOT_FOUND,
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiColorPicker>();
    registry.register::<UiColorPickerState>();
    registry.register::<UiColorPickerParts>();
    registry.register::<UiColorSwatch>();
    registry.register::<UiColorEyedropper>();
    registry.register::<UiColorPickerButton>();
    registry.register_blob(PRESETS_BLOB);
    registry.register_blob(RECENT_PRESETS_BLOB);
    registry.register_blob(CAPTURE_BLOB);
}

/// Defines the kinds `color_picker` and `color_picker_button` when they are missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "color_picker", "ColorPicker") {
        let column = UiBox {
            vertical: true,
            ..UiBox::default()
        };
        let mouse = UiMouse {
            filter: MOUSE_PASS,
            ..UiMouse::default()
        };
        registry.insert(e, (UiColorPicker::default(), column, mouse));
    }
    if let Some(e) = kinds::define(registry, "color_picker_button", "ColorPickerButton") {
        let toggle = button::UiPressable {
            toggle_mode: true,
            ..button::UiPressable::default()
        };
        let text = UiLabel {
            h_align: text::ALIGN_H_CENTER,
            trim_flags: 128,
            ..UiLabel::default()
        };
        let focus = UiFocus {
            mode: FOCUS_ALL,
            ..UiFocus::default()
        };
        registry.insert(e, (toggle, button::UiButton::default(), text, focus));
        registry.insert(e, (UiColorPickerButton::default(),));
    }
}

// ---------------------------------------------------------------------------------------------
// Theme and parts.

fn constant(registry: &Registry, e: Entity, name: &str) -> f32 {
    match resolve(registry, e, DATA_CONSTANT, name, "ColorPicker") {
        ThemeValue::Constant(v) => v as f32,
        _ => 0.0,
    }
}

fn icon(registry: &Registry, e: Entity, name: &str, ty: &str) -> Option<Entity> {
    resolve(registry, e, DATA_ICON, name, ty).entity()
}

fn texture_size(registry: &Registry, t: Option<Entity>) -> [f32; 2] {
    t.and_then(|t| registry.get::<UiTexture>(t))
        .map_or([0.0; 2], |t| [t.width as f32, t.height as f32])
}

fn base_scale(registry: &Registry) -> f32 {
    let s = registry.find_singleton(UI);
    s.and_then(|s| registry.get::<UiSettings>(s))
        .map_or(1.0, |s| s.theme_scale)
}

/// Spawns a control of `kind` last under `parent`. The picker's controls are plain children
/// laid out by their containers; `UiColorPickerParts` names them.
fn child(registry: &mut Registry, parent: Entity, kind: &str) -> Entity {
    spawn(registry, kind, Some(parent)).expect("a picker control's parent is a node")
}

fn min_size(registry: &mut Registry, e: Entity, size: [f32; 2]) {
    let p = registry.get_mut::<UiPlace>(e).unwrap();
    if p.min_size != size {
        p.min_size = size;
    }
}

fn expand(registry: &mut Registry, e: Entity, axis: usize) {
    registry.get_mut::<UiPlace>(e).unwrap().size_flags[axis] = SIZE_FILL | SIZE_EXPAND;
}

fn set_visible(registry: &mut Registry, e: Option<Entity>, on: bool) {
    if let Some(e) = e
        && let Some(c) = registry.get::<UiCanvas>(e).copied()
        && c.visible != on
    {
        registry.insert(e, (UiCanvas { visible: on, ..c },));
    }
}

fn set_label(registry: &mut Registry, e: Option<Entity>, s: &str) {
    let blob = registry.register_blob(TEXT_BLOB);
    if let Some(e) = e
        && registry.blob(e, blob) != Some(s.as_bytes())
    {
        registry.set_blob(e, blob, s.as_bytes().to_vec());
    }
}

/// Binds `e` to luna-ui's message `key`.
fn set_message(registry: &mut Registry, e: Option<Entity>, key: &str) {
    if let Some(e) = e {
        text::set_text(registry, e, msg(key));
    }
}

fn icon_button(registry: &mut Registry, p: Entity, row: Entity, icon_name: &str) -> Entity {
    let b = child(registry, row, "button");
    let i = icon(registry, p, icon_name, "ColorPicker");
    let bt = registry.get_mut::<button::UiButton>(b).unwrap();
    bt.icon = i;
    bt.icon_align = text::ALIGN_H_CENTER;
    min_size(registry, b, [28.0 * base_scale(registry), 0.0]);
    b
}

/// A flat toggle button showing message `key`.
fn flat_toggle(registry: &mut Registry, parent: Entity, key: &str) -> Entity {
    let b = child(registry, parent, "button");
    text::set_text(registry, b, msg(key));
    registry.get_mut::<button::UiButton>(b).unwrap().flat = true;
    registry
        .get_mut::<button::UiPressable>(b)
        .unwrap()
        .toggle_mode = true;
    registry.get_mut::<UiLabel>(b).unwrap().h_align = text::ALIGN_LEFT;
    b
}

/// A menu button of the picker (Godot's `FlatMenuButton` variation, toggle mode, focus all).
fn menu_part(registry: &mut Registry, row: Entity) -> (Entity, Entity) {
    let b = child(registry, row, "menu_button");
    let flat = registry.intern("FlatMenuButton").0;
    registry.get_mut::<UiStyle>(b).unwrap().variation = flat;
    let bt = registry.get_mut::<button::UiButton>(b).unwrap();
    bt.icon_align = text::ALIGN_H_CENTER;
    bt.flat = false;
    registry.get_mut::<UiFocus>(b).unwrap().mode = FOCUS_ALL;
    min_size(registry, b, [28.0 * base_scale(registry), 0.0]);
    let m = menu_button::button_popup(registry, b).expect("a menu button");
    (b, m)
}

/// Makes the parts of picker `p` (Godot's constructor) unless it has them.
fn ensure_parts(registry: &mut Registry, p: Entity) {
    if registry.get::<UiColorPickerParts>(p).is_some() {
        return;
    }
    let mut x = UiColorPickerParts::default();
    let margin = child(registry, p, "margin");
    let m = constant(registry, p, "margin") as i32;
    for side in ["margin_left", "margin_top", "margin_right", "margin_bottom"] {
        style::set_override(registry, margin, side, ThemeValue::Constant(m)).unwrap();
    }
    let column = child(registry, margin, "vbox");
    let shape_box = child(registry, column, "hbox");
    registry.get_mut::<UiBox>(shape_box).unwrap().alignment = ALIGN_CENTER;

    let row = child(registry, column, "hbox");
    x.pick = Some(icon_button(registry, p, row, "screen_picker"));
    let sample = child(registry, row, "control");
    expand(registry, sample, 0);
    registry.insert(sample, (UiInputLog {},));
    registry.get_mut::<UiFocus>(sample).unwrap().mode = FOCUS_NONE;
    let (shape_button, shape_menu) = menu_part(registry, row);
    for (i, name) in SHAPE_NAMES.iter().enumerate() {
        let id = index_to_shape(i) as i64;
        menu::add_check_item(registry, shape_menu, msg(*name), id, menu::CHECKABLE_RADIO).unwrap();
    }
    x.sample_row = Some(row);
    x.sample = Some(sample);
    x.shape_button = Some(shape_button);
    a11y::set_name(registry, x.pick.unwrap(), msg("ui.color_picker.pick"));
    a11y::set_name(registry, shape_button, msg("ui.color_picker.shape"));

    let row = child(registry, column, "hbox");
    let group = registry.spawn((button::UiButtonGroup::default(),));
    for (i, name) in MODE_NAMES.iter().enumerate().take(3) {
        let b = child(registry, row, "button");
        text::set_text(registry, b, msg(*name));
        expand(registry, b, 0);
        let pr = registry.get_mut::<button::UiPressable>(b).unwrap();
        pr.toggle_mode = true;
        pr.group = Some(group);
        for (name, item) in [
            ("pressed", "tab_selected"),
            ("hover_pressed", "tab_selected"),
            ("normal", "tab_unselected"),
            ("hover", "tab_hovered"),
        ] {
            let sb = resolve(registry, p, DATA_STYLEBOX, item, "TabContainer");
            style::set_override(registry, b, name, sb).unwrap();
        }
        x.modes[i] = Some(b);
    }
    let (mode_button, mode_menu) = menu_part(registry, row);
    for (i, name) in MODE_NAMES.iter().enumerate() {
        let name = msg(*name);
        menu::add_check_item(registry, mode_menu, name, i as i64, menu::CHECKABLE_RADIO).unwrap();
    }
    menu::add_separator(registry, mode_menu, "", -1).unwrap();
    let c = menu::add_check_item(
        registry,
        mode_menu,
        msg("ui.color_picker.colorized"),
        COLORIZE_ID,
        menu::CHECKABLE_CHECK_BOX,
    );
    c.unwrap();
    x.mode_row = Some(row);
    x.mode_button = Some(mode_button);
    a11y::set_name(registry, mode_button, msg("ui.color_picker.mode"));

    let grid = child(registry, column, "grid");
    registry.get_mut::<UiGrid>(grid).unwrap().columns = 3;
    expand(registry, grid, 0);
    let label_width = constant(registry, p, "label_width");
    for i in 0..5 {
        let l = child(registry, grid, "label");
        registry.get_mut::<UiPlace>(l).unwrap().size_flags[1] = SIZE_SHRINK_CENTER;
        min_size(registry, l, [label_width, 0.0]);
        let s = child(registry, grid, "hslider");
        registry.get_mut::<UiPlace>(s).unwrap().size_flags =
            [SIZE_FILL | SIZE_EXPAND, SIZE_SHRINK_CENTER];
        registry.get_mut::<UiFocus>(s).unwrap().mode = FOCUS_ACCESSIBILITY;
        let v = child(registry, grid, "spin_box");
        let sb = registry.get_mut::<spin_box::UiSpinBox>(v).unwrap();
        sb.select_all_on_focus = true;
        sb.alignment = text::ALIGN_RIGHT;
        range::share(registry, s, v).expect("both are ranges");
        for e in [s, v] {
            a11y::set_relations(registry, e, &[(a11y::REL_LABELLED_BY, l)]);
        }
        x.labels[i] = Some(l);
        x.slider[i] = Some(s);
        x.spin[i] = Some(v);
    }
    set_message(registry, x.labels[3], "ui.color_picker.letter.i");
    set_message(registry, x.labels[4], "ui.color_picker.letter.a");
    let (si, vi) = (x.slider[3].unwrap(), x.spin[3].unwrap());
    range::set_min(registry, si, -10.0).unwrap();
    range::set_max(registry, si, 10.0).unwrap();
    range::set_step(registry, si, 0.001).unwrap();
    for e in [si, vi] {
        registry.get_mut::<range::UiRange>(e).unwrap().allow_greater = true;
    }
    let sb = registry.get_mut::<spin_box::UiSpinBox>(vi).unwrap();
    sb.custom_arrow_step = 1.0;
    sb.custom_arrow_round = true;
    x.sliders = Some(grid);

    let row = child(registry, column, "hbox");
    let l = child(registry, row, "label");
    min_size(registry, l, [38.0 * base_scale(registry), 0.0]);
    let t = child(registry, row, "button");
    text::set_text(registry, t, "#");
    registry.get_mut::<button::UiButton>(t).unwrap().flat = true;
    min_size(registry, t, [28.0 * base_scale(registry), 0.0]);
    let h = child(registry, row, "line_edit");
    expand(registry, h, 0);
    registry
        .get_mut::<line_edit::UiTextEdit>(h)
        .unwrap()
        .select_all_on_focus = true;
    text::set_text(registry, h, msg("ui.color_picker.placeholder"));
    x.hex_copy = Some(icon_button(registry, p, row, "color_copy"));
    a11y::set_relations(registry, h, &[(a11y::REL_LABELLED_BY, l)]);
    x.hex_row = Some(row);
    x.hex_label = Some(l);
    x.hex_type = Some(t);
    x.hex = Some(h);

    let sw = child(registry, column, "vbox");
    let toggle = flat_toggle(registry, sw, "ui.color_picker.swatches");
    expand(registry, toggle, 0);
    let grid = child(registry, sw, "grid");
    registry.get_mut::<UiGrid>(grid).unwrap().columns = PRESET_COLUMNS as i32;
    expand(registry, grid, 0);
    set_visible(registry, Some(grid), false);
    let add = child(registry, grid, "button");
    registry.get_mut::<button::UiButton>(add).unwrap().icon = icon(registry, p, "add_preset", "");
    registry
        .get_mut::<button::UiButton>(add)
        .unwrap()
        .icon_align = text::ALIGN_H_CENTER;
    let recent = flat_toggle(registry, sw, "ui.color_picker.recent");
    let recents = child(registry, sw, "hbox");
    registry.get_mut::<UiPlace>(recents).unwrap().size_flags[1] = SIZE_SHRINK_BEGIN_FLAG;
    set_visible(registry, Some(recents), false);
    x.swatches = Some(sw);
    x.presets_toggle = Some(toggle);
    x.presets = Some(grid);
    x.add_preset = Some(add);
    a11y::set_name(registry, add, msg("ui.color_picker.add_swatch"));
    a11y::set_name(
        registry,
        x.hex_copy.unwrap(),
        msg("ui.color_picker.copy_code"),
    );
    x.recent_toggle = Some(recent);
    x.recents = Some(recents);
    x.margin = Some(margin);
    x.shape_box = Some(shape_box);
    registry.insert(p, (x,));
    let cp = *registry.get::<UiColorPicker>(p).unwrap();
    let st = UiColorPickerState {
        echo: 1.0,
        built_shape: u8::MAX,
        ..UiColorPickerState::default()
    };
    registry.insert(p, (st,));
    take_color(registry, p, cp.color, true);
}

/// Godot's `SIZE_SHRINK_BEGIN`: no flag.
const SIZE_SHRINK_BEGIN_FLAG: u8 = 0;

fn index_to_shape(i: usize) -> u8 {
    if i >= SHAPE_NONE as usize {
        i as u8 + 1
    } else {
        i as u8
    }
}

fn is_ok_shape(shape: u8) -> bool {
    matches!(
        shape,
        SHAPE_OKHSL_CIRCLE | SHAPE_OK_HS_RECTANGLE | SHAPE_OK_HL_RECTANGLE
    )
}

fn has_bar(shape: u8) -> bool {
    !matches!(shape, SHAPE_HSV_WHEEL | SHAPE_NONE)
}

/// Rebuilds the shape's controls when the shape changed: `main` (the square, wheel or circle)
/// and `bar` (the side slider).
fn build_shape(registry: &mut Registry, p: Entity, shape: u8) {
    let mut x = parts(registry, p);
    for e in [x.main.take(), x.bar.take()].into_iter().flatten() {
        if registry.contains(e) {
            registry.despawn(e);
        }
    }
    let shape_box = x.shape_box.unwrap();
    if shape != SHAPE_NONE {
        let sv = [
            constant(registry, p, "sv_width"),
            constant(registry, p, "sv_height"),
        ];
        let main = child(registry, shape_box, "control");
        min_size(registry, main, sv);
        if !matches!(
            shape,
            SHAPE_HSV_WHEEL | SHAPE_VHS_CIRCLE | SHAPE_OKHSL_CIRCLE
        ) {
            expand(registry, main, 0);
        }
        x.main = Some(main);
        if has_bar(shape) {
            let bar = child(registry, shape_box, "control");
            min_size(registry, bar, [constant(registry, p, "h_width"), 0.0]);
            x.bar = Some(bar);
        }
        for e in [x.main, x.bar].into_iter().flatten() {
            registry.insert(e, (UiInputLog {},));
            registry.get_mut::<UiFocus>(e).unwrap().mode = FOCUS_ALL;
        }
    }
    registry.insert(p, (x,));
}

fn parts(registry: &Registry, p: Entity) -> UiColorPickerParts {
    registry
        .get::<UiColorPickerParts>(p)
        .copied()
        .unwrap_or_default()
}

fn state(registry: &Registry, p: Entity) -> UiColorPickerState {
    registry
        .get::<UiColorPickerState>(p)
        .copied()
        .unwrap_or_default()
}

fn set_state(registry: &mut Registry, p: Entity, st: UiColorPickerState) {
    if registry.get::<UiColorPickerState>(p) != Some(&st) {
        registry.insert(p, (st,));
    }
}

fn picker(registry: &Registry, p: Entity) -> UiColorPicker {
    registry
        .get::<UiColorPicker>(p)
        .copied()
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// The colour model.

fn overbright(c: Rgba) -> bool {
    c[0] > 1.0 || c[1] > 1.0 || c[2] > 1.0
}

fn valid_hex(c: Rgba) -> bool {
    !overbright(c) && c[0] >= 0.0 && c[1] >= 0.0 && c[2] >= 0.0
}

/// Godot's `_copy_color_to_normalized_and_intensity`.
pub fn decompose(c: Rgba) -> (Rgba, f32) {
    let l = srgb_to_linear(c);
    let m = l[0].max(l[1]).max(l[2]).max(1.0);
    let n = linear_to_srgb([l[0] / m, l[1] / m, l[2] / m, l[3]]);
    (n, m.log2())
}

/// Godot's `_color_apply_intensity`.
pub fn apply_intensity(c: Rgba, intensity: f32) -> Rgba {
    if intensity == 0.0 {
        return c;
    }
    let l = srgb_to_linear(c);
    let m = 2f32.powf(intensity);
    linear_to_srgb([l[0] * m, l[1] * m, l[2] * m, c[3]])
}

/// Godot's `_set_pick_color`: the picker takes colour `c` (its intensity worked out again with
/// `calc_intensity`), keeps the HSV and OKHSL the last editor set (`keep_hsv`), and its controls
/// follow.
fn set_pick(registry: &mut Registry, p: Entity, c: Rgba, calc_intensity: bool, keep_hsv: bool) {
    let mut st = state(registry, p);
    let mut cp = picker(registry, p);
    if st.text_changed {
        st.text_changed = false;
        set_state(registry, p, st);
        add_recent_preset(registry, p, cp.color).ok();
        st = state(registry, p);
    }
    cp.color = c;
    if calc_intensity {
        (st.normalized, st.intensity) = decompose(c);
    }
    if !keep_hsv {
        st.hsv = hsv(st.normalized);
        st.okhsl = ok_hsl(st.normalized);
    }
    st.shown = c;
    set_state(registry, p, st);
    if registry.get::<UiColorPicker>(p) != Some(&cp) {
        registry.insert(p, (cp,));
    }
}

/// A colour written from outside (or the first one): the controls follow, sliders included.
fn take_color(registry: &mut Registry, p: Entity, c: Rgba, sliders: bool) {
    set_pick(registry, p, c, true, false);
    if sliders {
        update_sliders(registry, p);
    }
    update_text(registry, p);
}

/// The picker emits `color_changed`; a colour picker button's picker passes it on to the
/// button, which takes the colour and emits it too (Godot's `_color_changed`).
fn color_changed(registry: &mut Registry, p: Entity, cause: u32) {
    let c = picker(registry, p).color;
    let mut ev = events::event(registry, "color_changed", cause, p);
    ev.f = c.map(f64::from);
    events::emit(registry, ev, &[]);
    if let Some(b) = button_of_picker(registry, p) {
        let bt = registry.get_mut::<UiColorPickerButton>(b).unwrap();
        bt.color = c;
        bt.shown = c;
        ev.source = Some(b);
        events::emit(registry, ev, &[]);
    }
}

/// The slider maximum, step, spin box arrow step and whether greater values are allowed in
/// `mode` (Godot's `ColorMode` subclasses).
fn mode_limits(mode: u8) -> ([f64; 3], f64, f64, bool) {
    match mode {
        MODE_HSV | MODE_OKHSL => ([359.0, 100.0, 100.0], 1.0, 1.0, false),
        MODE_LINEAR => ([1.0; 3], 0.001, 0.01, true),
        _ => ([255.0; 3], 1.0, 1.0, true),
    }
}

/// The values the sliders show for the picker's colour in its mode (Godot's
/// `get_slider_value`, then `get_alpha_slider_value`).
fn slider_values(cp: &UiColorPicker, st: &UiColorPickerState) -> [f64; 4] {
    let n = st.normalized;
    let v = match cp.mode {
        MODE_HSV => {
            let [h, s, v] = hsv(n);
            [
                if s > 0.0 { h * 360.0 } else { st.cached[0] },
                if v > 0.0 { s * 100.0 } else { st.cached[1] },
                v * 100.0,
                n[3] * 255.0,
            ]
        }
        MODE_OKHSL => {
            let [h, s, l] = ok_hsl(n);
            [
                if s > 0.0 { h * 360.0 } else { st.cached[2] },
                if l > 0.0 { s * 100.0 } else { st.cached[3] },
                l * 100.0,
                n[3] * 255.0,
            ]
        }
        MODE_LINEAR => {
            let l = srgb_to_linear(n);
            [l[0], l[1], l[2], cp.color[3]]
        }
        _ => [n[0] * 255.0, n[1] * 255.0, n[2] * 255.0, n[3] * 255.0],
    };
    v.map(f64::from)
}

/// The normalised colour of slider values `v` in `mode` (Godot's `get_color`).
fn mode_color(mode: u8, v: [f32; 4]) -> Rgba {
    match mode {
        MODE_HSV => from_hsv(v[0] / 360.0, v[1] / 100.0, v[2] / 100.0, v[3] / 255.0),
        MODE_OKHSL => from_ok_hsl(v[0] / 360.0, v[1] / 100.0, v[2] / 100.0, v[3] / 255.0),
        MODE_LINEAR => linear_to_srgb(v),
        _ => v.map(|x| x / 255.0),
    }
}

/// Godot's `_update_color` with sliders: their limits and values from the colour, silently.
fn update_sliders(registry: &mut Registry, p: Entity) {
    let x = parts(registry, p);
    let cp = picker(registry, p);
    let st = state(registry, p);
    let (max, step, arrow, greater) = mode_limits(cp.mode);
    let values = slider_values(&cp, &st);
    for i in 0..3 {
        let (Some(s), Some(v)) = (x.slider[i], x.spin[i]) else {
            continue;
        };
        range::set_max(registry, s, max[i]).unwrap();
        range::set_step(registry, s, step).unwrap();
        for e in [s, v] {
            edit::<range::UiRange>(registry, e, |r| r.allow_greater = greater);
        }
        range::set_value_silent(registry, s, values[i]).unwrap();
        edit::<spin_box::UiSpinBox>(registry, v, |sb| sb.custom_arrow_step = arrow);
    }
    if let Some(a) = x.slider[4] {
        let amax = if cp.mode == MODE_LINEAR { 1.0 } else { 255.0 };
        range::set_max(registry, a, amax).unwrap();
        range::set_step(registry, a, step).unwrap();
        range::set_value_silent(registry, a, values[3]).unwrap();
    }
    if let Some(i) = x.slider[3] {
        range::set_value_silent(registry, i, st.intensity as f64).unwrap();
    }
    intensity_prefix(registry, p, st.intensity);
}

fn intensity_prefix(registry: &mut Registry, p: Entity, intensity: f32) {
    let Some(v) = parts(registry, p).spin[3] else {
        return;
    };
    let id = registry.register_blob(spin_box::PREFIX_BLOB);
    let prefix: &[u8] = if intensity < 0.0 { b"" } else { b"+" };
    if registry.blob(v, id).unwrap_or_default() != prefix {
        registry.set_blob(v, id, prefix.to_vec());
    }
}

/// Godot's `String::num(x, 3)`: at most three decimals, no trailing zeros.
fn num3(x: f32) -> String {
    let s = format!("{x:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// The field's text for the picker's colour (Godot's `_update_text_value`).
pub fn text_value(cp: &UiColorPicker) -> String {
    let c = cp.color;
    let alpha = cp.edit_alpha && c[3] < 1.0;
    if valid_hex(c) {
        to_html(c, alpha)
    } else {
        let mut t = format!("Color({}, {}, {}", num3(c[0]), num3(c[1]), num3(c[2]));
        if alpha {
            t += &format!(", {}", num3(c[3]));
        }
        t + ")"
    }
}

fn update_text(registry: &mut Registry, p: Entity) {
    let x = parts(registry, p);
    let cp = picker(registry, p);
    let hex = valid_hex(cp.color);
    set_label(registry, x.hex, &text_value(&cp));
    let kind = if hex {
        "ui.color_picker.hex"
    } else {
        "ui.color_picker.expression"
    };
    set_message(registry, x.hex_label, kind);
    set_label(registry, x.hex_type, if hex { "#" } else { "" });
    if let Some(t) = x.hex_type {
        let script = (!hex)
            .then(|| icon(registry, p, "color_script", ""))
            .flatten();
        let b = registry.get_mut::<button::UiButton>(t).unwrap();
        if b.icon != script {
            b.icon = script;
        }
    }
}

/// Parses the expression form `Color(r, g, b[, a])` (each argument a constant expression), a
/// quoted colour name or code, or an integer `0xRRGGBBAA`.
fn parse_expression(s: &str, current: Rgba) -> Option<Rgba> {
    let s = s.trim();
    if let Some(args) = s.strip_prefix("Color(").and_then(|a| a.strip_suffix(')')) {
        let v: Option<Vec<f32>> = args
            .split(',')
            .map(|a| spin_box::evaluate(a).map(|x| x as f32))
            .collect();
        return match *v?.as_slice() {
            [r, g, b] => Some([r, g, b, 1.0]),
            [r, g, b, a] => Some([r, g, b, a]),
            _ => None,
        };
    }
    if let Some(q) = s.strip_prefix('"').and_then(|q| q.strip_suffix('"')) {
        return Some(from_string(q, current));
    }
    spin_box::evaluate(s)
        .filter(|x| x.fract() == 0.0)
        .map(|x| hex(x as i64 as u32))
}

/// The colour text `s` names for a picker showing `cp` (Godot's `_html_submitted`), or `None`
/// when it names the same colour.
pub fn submitted_color(cp: &UiColorPicker, s: &str) -> Option<Rgba> {
    let old = cp.color;
    let mut c = if !valid_hex(old) {
        parse_expression(s, old).unwrap_or(old)
    } else {
        let t = s.trim();
        let c = from_string(t, old);
        let mut d = t.trim_start_matches('#').to_string();
        if !d.is_empty() && d.chars().all(|c| c.is_ascii_hexdigit()) {
            d = match d.len() {
                1 => d.repeat(6),
                2 => d.repeat(3),
                5 => d[..4].to_string(),
                7 => d[..6].to_string(),
                _ => d,
            };
        }
        from_string(&d, c)
    };
    if !cp.edit_alpha {
        c[3] = old[3];
    }
    (c != old).then_some(c)
}

// ---------------------------------------------------------------------------------------------
// Presets.

fn colors(registry: &Registry, e: Entity, blob: &str) -> Vec<Rgba> {
    let Some(id) = registry.blob_id(blob) else {
        return vec![];
    };
    let b = registry.blob(e, id).unwrap_or_default();
    b.as_chunks::<16>()
        .0
        .iter()
        .map(|c| {
            std::array::from_fn(|i| f32::from_le_bytes(c[i * 4..i * 4 + 4].try_into().unwrap()))
        })
        .collect()
}

fn set_colors(registry: &mut Registry, e: Entity, blob: &str, list: &[Rgba]) {
    let id = registry.register_blob(blob);
    let bytes: Vec<u8> = list
        .iter()
        .flatten()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    registry.set_blob(e, id, bytes);
}

fn picker_of(registry: &Registry, p: Entity) -> Result<(), String> {
    registry
        .get::<UiColorPicker>(p)
        .map(|_| ())
        .ok_or_else(|| format!("entity {} is no colour picker", p.to_bits()))
}

/// The swatches of picker `p`, oldest first (Godot's `get_presets`).
pub fn presets(registry: &Registry, p: Entity) -> Vec<Rgba> {
    colors(registry, p, PRESETS_BLOB)
}

/// The recent colours of picker `p`, oldest first (Godot's `get_recent_presets`).
pub fn recent_presets(registry: &Registry, p: Entity) -> Vec<Rgba> {
    colors(registry, p, RECENT_PRESETS_BLOB)
}

/// Adds swatch `c` to picker `p`, or moves it to the end (Godot's `add_preset`). Emits nothing.
pub fn add_preset(registry: &mut Registry, p: Entity, c: Rgba) -> Result<(), String> {
    picker_of(registry, p)?;
    let mut list = presets(registry, p);
    list.retain(|&x| x != c);
    list.push(c);
    set_colors(registry, p, PRESETS_BLOB, &list);
    Ok(())
}

/// Removes swatch `c` from picker `p` (Godot's `erase_preset`). Emits nothing.
pub fn erase_preset(registry: &mut Registry, p: Entity, c: Rgba) -> Result<(), String> {
    picker_of(registry, p)?;
    let mut list = presets(registry, p);
    list.retain(|&x| x != c);
    set_colors(registry, p, PRESETS_BLOB, &list);
    Ok(())
}

/// Adds `c` to the recent colours of picker `p`, newest last, dropping the oldest past nine; a
/// colour already there stays where it is (Godot's `add_recent_preset`). Emits nothing.
pub fn add_recent_preset(registry: &mut Registry, p: Entity, c: Rgba) -> Result<(), String> {
    picker_of(registry, p)?;
    let mut list = recent_presets(registry, p);
    if !list.contains(&c) {
        if list.len() >= PRESET_COLUMNS {
            list.remove(0);
        }
        list.push(c);
        set_colors(registry, p, RECENT_PRESETS_BLOB, &list);
    }
    Ok(())
}

/// Removes `c` from the recent colours of picker `p` (Godot's `erase_recent_preset`).
pub fn erase_recent_preset(registry: &mut Registry, p: Entity, c: Rgba) -> Result<(), String> {
    picker_of(registry, p)?;
    let mut list = recent_presets(registry, p);
    list.retain(|&x| x != c);
    set_colors(registry, p, RECENT_PRESETS_BLOB, &list);
    Ok(())
}

/// Keeps the swatch buttons of `container` the colours of `list` (recent ones newest first).
fn sync_swatches(
    registry: &mut Registry,
    p: Entity,
    container: Entity,
    list: &[Rgba],
    recent: bool,
) {
    let kids = tree::children(registry, container);
    let have: Vec<(Entity, Rgba)> = kids
        .iter()
        .filter_map(|&k| registry.get::<UiColorSwatch>(k).map(|s| (k, s.color)))
        .collect();
    let want: Vec<Rgba> = if recent {
        list.iter().rev().copied().collect()
    } else {
        list.to_vec()
    };
    if have.iter().map(|h| h.1).eq(want.iter().copied()) {
        return;
    }
    for (k, _) in have {
        registry.despawn(k);
    }
    let group = registry.spawn((button::UiButtonGroup::default(),));
    for c in want {
        let s = child(registry, container, "control");
        let toggle = button::UiPressable {
            toggle_mode: true,
            group: Some(group),
            ..button::UiPressable::default()
        };
        let swatch = UiColorSwatch {
            picker: Some(p),
            color: c,
            recent,
        };
        registry.insert(s, (toggle, swatch, UiInputLog {}));
        registry.get_mut::<UiFocus>(s).unwrap().mode = FOCUS_ALL;
        let tip = match recent {
            true => msg("ui.color_picker.recent_swatch"),
            false => msg("ui.color_picker.swatch"),
        };
        let code = to_html(c, c[3] < 1.0);
        input::set_tooltip(registry, s, tip.with(args! { code: code }));
    }
}

// ---------------------------------------------------------------------------------------------
// Keeping the parts in step.

/// Keeps picker `p`'s parts as its settings ask: visibility, the shape's controls, the mode's
/// labels and buttons, the swatches, and a colour written from outside.
fn sync_picker(registry: &mut Registry, p: Entity) {
    ensure_parts(registry, p);
    let cp = picker(registry, p);
    let mut st = state(registry, p);
    let x = parts(registry, p);
    if !st.built || st.built_shape != cp.shape {
        build_shape(registry, p, cp.shape);
        st = state(registry, p);
        st.built_shape = cp.shape;
        st.dragging = 0;
        st.spinning = false;
        set_state(registry, p, st);
        if let Some(m) = x
            .shape_button
            .and_then(|b| menu_button::button_popup(registry, b).ok())
        {
            for it in menu::menu_items(registry, m) {
                let id = registry.get::<menu::UiMenuItem>(it).unwrap().id;
                let on = id == cp.shape as i64;
                if registry.get::<menu::UiMenuItem>(it).unwrap().checked != on {
                    registry.get_mut::<menu::UiMenuItem>(it).unwrap().checked = on;
                }
            }
        }
        if let Some(b) = x.shape_button {
            let names = [
                "shape_rect",
                "shape_rect_wheel",
                "shape_circle",
                "shape_circle",
            ];
            let name = match cp.shape {
                SHAPE_HSV_RECTANGLE..=SHAPE_OKHSL_CIRCLE => names[cp.shape as usize],
                _ => "shape_rect",
            };
            let i = icon(registry, p, name, "");
            registry.get_mut::<button::UiButton>(b).unwrap().icon = i;
        }
    }
    if !st.built || st.built_mode != cp.mode {
        st.built_mode = cp.mode;
        st.built = true;
        set_state(registry, p, st);
        for (i, label) in LABELS[cp.mode as usize % 4].iter().enumerate() {
            set_message(registry, x.labels[i], label);
            if let Some(b) = x.modes[i] {
                button::set_pressed_silent(registry, b, i == cp.mode as usize);
            }
        }
        update_sliders(registry, p);
    }
    if let Some(m) = x
        .mode_button
        .and_then(|b| menu_button::button_popup(registry, b).ok())
    {
        for it in menu::menu_items(registry, m) {
            let id = registry.get::<menu::UiMenuItem>(it).unwrap().id;
            let on = match id {
                0..=3 => id == cp.mode as i64,
                COLORIZE_ID => cp.colorize_sliders,
                _ => continue,
            };
            if registry.get::<menu::UiMenuItem>(it).unwrap().checked != on {
                registry.get_mut::<menu::UiMenuItem>(it).unwrap().checked = on;
            }
        }
    }
    let st = state(registry, p);
    if st.shown != cp.color {
        take_color(registry, p, cp.color, true);
    }
    let shape = cp.shape != SHAPE_NONE;
    set_visible(registry, x.shape_box, shape);
    set_visible(registry, x.shape_button, shape);
    set_visible(registry, x.sample_row, cp.sampler_visible);
    set_visible(registry, x.mode_row, cp.color_modes_visible);
    set_visible(registry, x.sliders, cp.sliders_visible);
    set_visible(registry, x.hex_row, cp.hex_visible);
    set_visible(registry, x.swatches, cp.presets_visible);
    for i in 3..5 {
        let on = if i == 3 {
            cp.edit_intensity
        } else {
            cp.edit_alpha
        };
        set_visible(registry, x.labels[i], on);
        set_visible(registry, x.slider[i], on);
        set_visible(registry, x.spin[i], on);
    }
    if let Some(a) = x.add_preset {
        let disabled = !cp.can_add_swatches;
        if registry.get::<button::UiPressable>(a).unwrap().disabled != disabled {
            button::set_disabled(registry, a, disabled);
        }
        let mode = if disabled { FOCUS_NONE } else { FOCUS_ALL };
        edit::<UiFocus>(registry, a, |f| f.mode = mode);
    }
    let open = |w: &Registry, e: Option<Entity>| e.is_some_and(|e| button::is_pressed(w, e));
    let (po, ro) = (
        open(registry, x.presets_toggle),
        open(registry, x.recent_toggle),
    );
    set_visible(registry, x.presets, po);
    set_visible(registry, x.recents, ro);
    for (t, on) in [(x.presets_toggle, po), (x.recent_toggle, ro)] {
        if let Some(t) = t {
            let i = icon(
                registry,
                p,
                if on { "expanded_arrow" } else { "folded_arrow" },
                "",
            );
            edit::<button::UiButton>(registry, t, |b| b.icon = i);
        }
    }
    if let Some(g) = x.presets {
        let list = presets(registry, p);
        sync_swatches(registry, p, g, &list, false);
    }
    if let Some(r) = x.recents {
        let list = recent_presets(registry, p);
        sync_swatches(registry, p, r, &list, true);
    }
    let mut st = state(registry, p);
    if !st.styled || st.colorized != cp.colorize_sliders {
        st.styled = true;
        st.colorized = cp.colorize_sliders;
        set_state(registry, p, st);
        style_sliders(registry, p, &x, cp.colorize_sliders);
    }
}

/// Godot's `_reset_sliders_theme` and `set_colorize_sliders`: the bar arrow as grabber and,
/// colorized, an empty track under the gradient.
fn style_sliders(registry: &mut Registry, p: Entity, x: &UiColorPickerParts, colorize: bool) {
    let arrow = icon(registry, p, "bar_arrow", "");
    let center = constant(registry, p, "center_slider_grabbers") as i32;
    let offset = (8.0 * base_scale(registry)) as i32;
    let empty = empty_box(registry, p);
    for s in [0, 1, 2, 4].map(|i| x.slider[i]).into_iter().flatten() {
        style::set_override(registry, s, "grabber", ThemeValue::Icon(arrow)).unwrap();
        style::set_override(registry, s, "grabber_highlight", ThemeValue::Icon(arrow)).unwrap();
        style::set_override(registry, s, "grabber_offset", ThemeValue::Constant(offset)).unwrap();
        style::set_override(registry, s, "center_grabber", ThemeValue::Constant(center)).unwrap();
        if colorize {
            style::set_override(registry, s, "slider", ThemeValue::StyleBox(Some(empty))).unwrap();
        } else {
            style::clear_override(registry, s, DATA_STYLEBOX, "slider").unwrap();
        }
    }
}

/// Changes `e`'s `T` with `f`; writes (and logs a change) only when something changed.
fn edit<T: luna_ecs::Component + PartialEq + Copy>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&mut T),
) {
    if let Some(mut v) = registry.get::<T>(e).copied() {
        f(&mut v);
        if registry.get::<T>(e) != Some(&v) {
            *registry.get_mut::<T>(e).unwrap() = v;
        }
    }
}

/// The empty style box picker `p`'s colorized sliders draw their track with: an entity under
/// the picker, so it goes with it.
fn empty_box(registry: &mut Registry, p: Entity) -> Entity {
    let mut x = parts(registry, p);
    if let Some(t) = x.track.filter(|&t| registry.contains(t)) {
        return t;
    }
    let t = registry.spawn((style::UiStyleBoxEmpty::default(),));
    registry.attach(t, p, None).expect("a picker is a node");
    x.track = Some(t);
    registry.insert(p, (x,));
    t
}

// ---------------------------------------------------------------------------------------------
// Events.

/// The UI nodes with a `T` (kind definitions hold one too).
fn nodes<T: luna_ecs::Component>(registry: &mut Registry) -> Vec<(Entity, T)> {
    let mut v = all::<T>(registry);
    v.retain(|(e, _)| registry.get::<UiNode>(*e).is_some());
    v
}

/// The events cursor of the colour widgets: events from their parts since the last step.
pub(crate) struct ColorEvents(EventCursor);

pub(crate) static COLOR_EVENTS: luna_app::Slot<ColorEvents> = luna_app::Slot::new();

/// After routing and before each layout: handles the events the pickers' parts and the colour
/// picker buttons emitted, then keeps every picker's parts in step.
pub(crate) fn step(registry: &mut Registry) {
    let mut cursor = match COLOR_EVENTS.take(registry) {
        Some(ColorEvents(c)) => c,
        None => events::cursor(registry),
    };
    let read = events::read(registry, &mut cursor).unwrap_or_else(|missed| {
        log::warn!("colour pickers missed {} UI events", missed.lost);
        vec![]
    });
    let busy = !nodes::<UiColorPicker>(registry).is_empty()
        || !nodes::<UiColorPickerButton>(registry).is_empty();
    if busy {
        for ev in read {
            handle(registry, ev);
        }
        for (b, _) in nodes::<UiColorPickerButton>(registry) {
            sync_button(registry, b);
        }
        for (p, _) in nodes::<UiColorPicker>(registry) {
            if registry.get::<UiNode>(p).is_some() {
                sync_picker(registry, p);
            }
        }
    }
    // What the pickers emitted while handling is theirs: skip it.
    let end = events::cursor(registry);
    COLOR_EVENTS.put(registry, ColorEvents(end));
}

/// The picker holding control `e` (its nearest picker ancestor), and the control: a menu
/// answers for its button.
fn owner(registry: &Registry, e: Entity) -> Option<(Entity, Entity)> {
    let e = match registry.get::<UiWindow>(e).and_then(|w| w.owner) {
        Some(o) if registry.get::<menu::UiMenu>(e).is_some() => o,
        _ => e,
    };
    let mut x = tree::parent(registry, e)?;
    loop {
        if registry.get::<UiColorPicker>(x).is_some() {
            return Some((x, e));
        }
        x = tree::parent(registry, x)?;
    }
}

fn handle(registry: &mut Registry, (ev, payload): Received) {
    let Some(src) = ev.source.filter(|&s| registry.contains(s)) else {
        return;
    };
    let kind = registry
        .symbol_name(luna_ecs::Symbol(ev.kind))
        .unwrap_or("")
        .to_string();
    if registry.get::<UiColorPickerButton>(src).is_some() {
        if kind == "pressed" {
            button_pressed(registry, src, ev.cause);
        }
        return;
    }
    if let Some(b) = popup_button(registry, src) {
        if kind == "popup_hidden" {
            popup_closed(registry, b, ev.cause);
        }
        return;
    }
    if let Some(e) = registry.get::<UiColorEyedropper>(src).copied() {
        if kind == "input"
            && let Some(p) = e.picker.filter(|&p| registry.contains(p))
        {
            eyedropper_input(registry, p, src, &ev, &payload);
        }
        return;
    }
    if let Some(w) = window_eyedropper(registry, src) {
        if kind == "popup_hidden" {
            let p = registry.get::<UiColorEyedropper>(w).and_then(|e| e.picker);
            if let Some(p) = p.filter(|&p| registry.contains(p)) {
                end_eyedropper(registry, p, None, ev.cause);
            }
        }
        return;
    }
    let Some((p, part)) = owner(registry, src) else {
        return;
    };
    ensure_parts(registry, p);
    let x = parts(registry, p);
    let is = |e: Option<Entity>| e == Some(part);
    let cause = ev.cause;
    match kind.as_str() {
        "value_changed" if x.slider.contains(&Some(part)) => slider_changed(registry, p, cause),
        "drag_started" if x.slider.contains(&Some(part)) => {
            let mut st = state(registry, p);
            st.slider_drag = true;
            set_state(registry, p, st);
        }
        "drag_ended" if x.slider.contains(&Some(part)) => {
            let mut st = state(registry, p);
            st.slider_drag = false;
            set_state(registry, p, st);
            if picker(registry, p).deferred_mode {
                color_changed(registry, p, cause);
            }
            let c = picker(registry, p).color;
            add_recent_preset(registry, p, c).ok();
        }
        "pressed" if x.modes.contains(&Some(part)) => {
            let i = x.modes.iter().position(|&m| m == Some(part)).unwrap();
            set_mode(registry, p, i as u8);
        }
        "id_pressed" if is(x.mode_button) => match ev.i[0] {
            COLORIZE_ID => {
                let c = registry.get_mut::<UiColorPicker>(p).unwrap();
                c.colorize_sliders = !c.colorize_sliders;
            }
            id @ 0..=3 => set_mode(registry, p, id as u8),
            _ => {}
        },
        "id_pressed" if is(x.shape_button) => {
            registry.get_mut::<UiColorPicker>(p).unwrap().shape = ev.i[0] as u8;
        }
        "pressed" if is(x.pick) => start_eyedropper(registry, p),
        "pressed" if is(x.hex_copy) => {
            let t = text::text(registry, x.hex.unwrap());
            if let Some(svc) = luna_platform_module::services(registry) {
                svc.set_clipboard(&t);
            }
        }
        "pressed" if is(x.add_preset) => {
            let c = picker(registry, p).color;
            add_preset(registry, p, c).ok();
            let mut out = events::event(registry, "preset_added", cause, p);
            out.f = c.map(f64::from);
            events::emit(registry, out, &[]);
        }
        "text_changed" if is(x.hex) => {
            let mut st = state(registry, p);
            st.text_changed = true;
            set_state(registry, p, st);
        }
        "text_submitted" if is(x.hex) => {
            text_submitted(registry, p, &String::from_utf8_lossy(&payload), cause)
        }
        "editing_toggled" if is(x.hex) && ev.i[0] == 0 => {
            let t = text::text(registry, part);
            text_submitted(registry, p, &t, cause);
        }
        "pressed" if registry.get::<UiColorSwatch>(part).is_some() => {
            let c = registry.get::<UiColorSwatch>(part).unwrap().color;
            set_pick(registry, p, c, true, false);
            update_sliders(registry, p);
            update_text(registry, p);
            add_recent_preset(registry, p, c).ok();
            color_changed(registry, p, cause);
        }
        "input" if registry.get::<UiColorSwatch>(part).is_some() => {
            swatch_input(registry, p, part, &ev, &payload)
        }
        "input" if is(x.sample) => sample_input(registry, p, &ev, &payload),
        "input" if is(x.main) || is(x.bar) => {
            let which = if is(x.main) { 1 } else { 2 };
            shape_input(registry, p, part, which, &ev, &payload);
        }
        "focus_entered" | "focus_exited" if is(x.main) || is(x.bar) => {
            let mut st = state(registry, p);
            st.cursor_editing = kind == "focus_entered";
            set_state(registry, p, st);
        }
        _ => {}
    }
}

fn set_mode(registry: &mut Registry, p: Entity, mode: u8) {
    if mode > MODE_OKHSL {
        return;
    }
    registry.get_mut::<UiColorPicker>(p).unwrap().mode = mode;
}

/// Godot's `_slider_value_changed`.
fn slider_changed(registry: &mut Registry, p: Entity, cause: u32) {
    let x = parts(registry, p);
    let cp = picker(registry, p);
    let mut st = state(registry, p);
    let value = |w: &Registry, e: Option<Entity>| {
        e.and_then(|e| w.get::<range::UiRange>(e))
            .map_or(0.0, |r| r.value as f32)
    };
    let mut v = [0, 1, 2, 4].map(|i| value(registry, x.slider[i]));
    st.intensity = value(registry, x.slider[3]);
    let mut n = mode_color(cp.mode, v);
    if cp.edit_intensity && overbright(n) && matches!(cp.mode, MODE_RGB | MODE_LINEAR) {
        // Godot's `_greater_value_inputted`: the excess becomes intensity.
        let mut lin = srgb_to_linear(cp.color);
        if cp.mode == MODE_RGB {
            let mut prev = cp.color;
            for i in 0..3 {
                if v[i] > 255.0 {
                    prev[i] = v[i] / 255.0;
                }
            }
            lin = srgb_to_linear(prev);
        } else {
            for i in 0..3 {
                if v[i] > 1.0 + 1e-6 {
                    lin[i] = v[i];
                }
            }
        }
        let m = lin[0].max(lin[1]).max(lin[2]).max(1.0);
        let scaled = [lin[0] / m, lin[1] / m, lin[2] / m, lin[3]];
        let shown = if cp.mode == MODE_RGB {
            linear_to_srgb(scaled).map(|x| x * 255.0)
        } else {
            scaled
        };
        for i in 0..3 {
            v[i] = shown[i];
            range::set_value_silent(registry, x.slider[i].unwrap(), shown[i] as f64).unwrap();
        }
        st.intensity = m.log2();
        range::set_value_silent(registry, x.slider[3].unwrap(), st.intensity as f64).unwrap();
        n = mode_color(cp.mode, v);
    }
    st.normalized = n;
    let keep = match cp.mode {
        MODE_HSV => {
            if v[1] > 0.0 || v[0] != st.cached[0] {
                st.cached[0] = v[0];
            }
            if v[2] > 0.0 || v[1] != st.cached[1] {
                st.cached[1] = v[1];
            }
            st.hsv = [v[0] / 360.0, v[1] / 100.0, v[2] / 100.0];
            st.okhsl = ok_hsl(n);
            true
        }
        MODE_OKHSL => {
            if v[1] > 0.0 || v[0] != st.cached[2] {
                st.cached[2] = v[0];
            }
            if v[2] > 0.0 || v[1] != st.cached[3] {
                st.cached[3] = v[1];
            }
            st.okhsl = [v[0] / 360.0, v[1] / 100.0, v[2] / 100.0];
            st.hsv = hsv(n);
            true
        }
        _ => false,
    };
    set_state(registry, p, st);
    intensity_prefix(registry, p, st.intensity);
    let c = apply_intensity(n, st.intensity);
    set_pick(registry, p, c, false, keep);
    update_text(registry, p);
    let st = state(registry, p);
    if !cp.deferred_mode || !st.slider_drag {
        color_changed(registry, p, cause);
    }
}

fn text_submitted(registry: &mut Registry, p: Entity, s: &str, cause: u32) {
    let cp = picker(registry, p);
    if let Some(c) = submitted_color(&cp, s) {
        take_color(registry, p, c, true);
        color_changed(registry, p, cause);
    } else {
        update_text(registry, p);
    }
}

/// The record an `input` event carries, and whether it is a left button press or release.
fn record(payload: &[u8]) -> Option<InputEvent> {
    (payload.len() == size_of::<InputEvent>()).then(|| InputEvent::from_bytes(payload))
}

fn button_name(registry: &Registry, r: &InputEvent) -> String {
    registry
        .symbol_name(luna_ecs::Symbol(r.code))
        .unwrap_or("")
        .to_string()
}

fn pressed(r: &InputEvent) -> bool {
    r.flags & luna_platform_module::INPUT_PRESSED != 0
}

/// Whether key record `r` is an input of action `name`.
fn is_action(registry: &mut Registry, r: &InputEvent, name: &str, exact: bool) -> bool {
    let Some(dev) = input::device_event(registry, r) else {
        return false;
    };
    let apple = luna_platform::command_is_meta();
    input::action_matches(registry, name, &dev, exact, apple)
}

fn swatch_input(
    registry: &mut Registry,
    p: Entity,
    s: Entity,
    ev: &events::UiEvent,
    payload: &[u8],
) {
    let Some(r) = record(payload) else {
        return;
    };
    let sw = *registry.get::<UiColorSwatch>(s).unwrap();
    let remove = match r.kind {
        INPUT_MOUSE_BUTTON => pressed(&r) && button_name(registry, &r) == "Right",
        INPUT_KEY => pressed(&r) && is_action(registry, &r, "ui_colorpicker_delete_preset", false),
        _ => false,
    };
    if remove && !sw.recent && picker(registry, p).can_add_swatches {
        erase_preset(registry, p, sw.color).ok();
        let mut out = events::event(registry, "preset_removed", ev.cause, p);
        out.f = sw.color.map(f64::from);
        events::emit(registry, out, &[]);
    }
}

/// Godot's `_sample_input`: with the old colour shown, a left press on it or `ui_accept`
/// reverts to it.
fn sample_input(registry: &mut Registry, p: Entity, ev: &events::UiEvent, payload: &[u8]) {
    let cp = picker(registry, p);
    let Some(r) = record(payload) else {
        return;
    };
    if !cp.display_old_color {
        return;
    }
    let size = registry
        .get::<UiRect>(ev.source.unwrap())
        .map_or([0.0; 2], |r| r.size);
    let revert = match r.kind {
        INPUT_MOUSE_BUTTON => {
            let [x, y] = [ev.f[0] as f32, ev.f[1] as f32];
            pressed(&r)
                && button_name(registry, &r) == "Left"
                && (0.0..size[0] * 0.5).contains(&x)
                && (0.0..size[1] * 0.95).contains(&y)
        }
        INPUT_KEY => pressed(&r) && is_action(registry, &r, "ui_accept", true),
        _ => false,
    };
    if revert {
        take_color(registry, p, cp.old_color, true);
        color_changed(registry, p, ev.cause);
    }
}

// ---------------------------------------------------------------------------------------------
// Shapes.

/// Godot's `apply_color`: the colour from the kept HSV (or OKHSL for OK shapes), with the
/// intensity; `color_changed` unless deferred.
fn apply_shape(registry: &mut Registry, p: Entity, cause: u32) {
    let cp = picker(registry, p);
    let mut st = state(registry, p);
    let a = st.normalized[3];
    st.normalized = if is_ok_shape(cp.shape) {
        from_ok_hsl(st.okhsl[0], st.okhsl[1], st.okhsl[2], a)
    } else {
        from_hsv(st.hsv[0], st.hsv[1], st.hsv[2], a)
    };
    set_state(registry, p, st);
    let c = apply_intensity(st.normalized, st.intensity);
    set_pick(registry, p, c, false, true);
    update_sliders(registry, p);
    update_text(registry, p);
    if !cp.deferred_mode {
        color_changed(registry, p, cause);
    }
}

/// Godot's shape `gui_input` handlers for the main control (`which` 1) or the bar (2).
fn shape_input(
    registry: &mut Registry,
    p: Entity,
    e: Entity,
    which: u8,
    ev: &events::UiEvent,
    payload: &[u8],
) {
    let Some(r) = record(payload) else {
        return;
    };
    if r.kind == INPUT_KEY {
        shape_key(registry, p, which, &r, ev.cause);
        return;
    }
    let mut st = state(registry, p);
    let at = [ev.f[0] as f32, ev.f[1] as f32];
    let click = match r.kind {
        INPUT_MOUSE_BUTTON if button_name(registry, &r) == "Left" => {
            if !pressed(&r) {
                if st.dragging == which {
                    st.dragging = 0;
                    st.spinning = false;
                    set_state(registry, p, st);
                    color_changed(registry, p, ev.cause);
                    let c = picker(registry, p).color;
                    add_recent_preset(registry, p, c).ok();
                }
                return;
            }
            st.dragging = which;
            true
        }
        INPUT_POINTER_MOVED if st.dragging == which => false,
        _ => return,
    };
    set_state(registry, p, st);
    let size = registry.get::<UiRect>(e).map_or([1.0; 2], |r| r.size);
    let size = size.map(|s| s.max(1.0));
    let cp = picker(registry, p);
    let mut st = state(registry, p);
    let unit = [
        (at[0] / size[0]).clamp(0.0, 1.0),
        (at[1] / size[1]).clamp(0.0, 1.0),
    ];
    let center = [size[0] * 0.5, size[1] * 0.5];
    let d = [at[0] - center[0], at[1] - center[1]];
    let dist = (d[0] * d[0] + d[1] * d[1]).sqrt();
    let angle = {
        let a = d[1].atan2(d[0]);
        (if a >= 0.0 {
            a
        } else {
            std::f32::consts::TAU + a
        }) / std::f32::consts::TAU
    };
    let cancel = |w: &mut Registry, mut st: UiColorPickerState| {
        st.dragging = 0;
        set_state(w, p, st);
    };
    match (cp.shape, which) {
        (SHAPE_HSV_RECTANGLE, 1) => [st.hsv[1], st.hsv[2]] = [unit[0], 1.0 - unit[1]],
        (SHAPE_HSV_RECTANGLE, _) => st.hsv[0] = unit[1],
        (SHAPE_HSV_WHEEL, _) => {
            if click && !st.spinning {
                if dist >= center[0] * WHEEL_RADIUS * 2.0 && dist <= center[0] {
                    st.spinning = true;
                } else if dist > center[0] {
                    return cancel(registry, st);
                }
            }
            if st.spinning {
                st.hsv[0] = angle;
            } else {
                let ring = size.map(|s| s * std::f32::consts::FRAC_1_SQRT_2 * WHEEL_RADIUS);
                let u = [
                    (at[0] - (center[0] - ring[0])) / (ring[0] * 2.0),
                    (at[1] - (center[1] - ring[1])) / (ring[1] * 2.0),
                ];
                if click && !(0.0..=1.0).contains(&u[0]) || click && !(0.0..=1.0).contains(&u[1]) {
                    return cancel(registry, st);
                }
                st.hsv[1] = u[0].clamp(0.0, 1.0);
                st.hsv[2] = 1.0 - u[1].clamp(0.0, 1.0);
            }
        }
        (SHAPE_VHS_CIRCLE | SHAPE_OKHSL_CIRCLE, 1) => {
            if click && dist > center[0] {
                return cancel(registry, st);
            }
            let s = (dist / center[0]).clamp(0.0, 1.0);
            st.hsv[0] = angle;
            st.hsv[1] = s;
            st.okhsl[0] = angle;
            st.okhsl[1] = s;
        }
        (SHAPE_VHS_CIRCLE, _) => st.hsv[2] = 1.0 - unit[1],
        (SHAPE_OKHSL_CIRCLE | SHAPE_OK_HS_RECTANGLE, 2) => st.okhsl[2] = 1.0 - unit[1],
        (SHAPE_OK_HS_RECTANGLE, _) => [st.okhsl[0], st.okhsl[1]] = [unit[0], 1.0 - unit[1]],
        (SHAPE_OK_HL_RECTANGLE, 1) => [st.okhsl[0], st.okhsl[2]] = [unit[0], 1.0 - unit[1]],
        (SHAPE_OK_HL_RECTANGLE, _) => st.okhsl[1] = 1.0 - unit[1],
        _ => return,
    }
    set_state(registry, p, st);
    apply_shape(registry, p, ev.cause);
}

/// Godot's `handle_cursor_editing` and `_update_cursor`: `ui_accept` toggles cursor editing,
/// `ui_cancel` leaves it, and while editing the arrows move the cursor (faster while held).
fn shape_key(registry: &mut Registry, p: Entity, which: u8, r: &InputEvent, cause: u32) {
    if !pressed(r) {
        return;
    }
    let mut st = state(registry, p);
    let cp = picker(registry, p);
    if is_action(registry, r, "ui_accept", true)
        && r.flags & luna_platform_module::INPUT_REPEAT == 0
    {
        st.cursor_editing = !st.cursor_editing;
        return set_state(registry, p, st);
    }
    if st.cursor_editing && is_action(registry, r, "ui_cancel", true) {
        st.cursor_editing = false;
        return set_state(registry, p, st);
    }
    if cp.shape == SHAPE_HSV_WHEEL && !st.cursor_editing {
        if !st.wheel_square && is_action(registry, r, "ui_down", false) {
            st.wheel_square = true;
        } else if st.wheel_square && is_action(registry, r, "ui_up", false) {
            st.wheel_square = false;
        }
        return set_state(registry, p, st);
    }
    if !st.cursor_editing {
        return;
    }
    let mut v = [0.0f32; 2];
    for (name, axis, sign) in [
        ("ui_left", 0, -1.0),
        ("ui_right", 0, 1.0),
        ("ui_up", 1, -1.0),
        ("ui_down", 1, 1.0),
    ] {
        if is_action(registry, r, name, false) {
            v[axis] += sign;
        }
    }
    if v == [0.0; 2] {
        st.echo = 1.0;
        return set_state(registry, p, st);
    }
    let echo = r.flags & luna_platform_module::INPUT_REPEAT != 0;
    st.echo = if echo {
        (st.echo * 1.1).clamp(1.0, 25.0)
    } else {
        1.0
    };
    let v = v.map(|x| x * st.echo);
    let em = st.echo;
    let c01 = |x: f32| x.clamp(0.0, 1.0);
    match (cp.shape, which) {
        (SHAPE_HSV_RECTANGLE, 1) => {
            st.hsv[1] = c01(st.hsv[1] + v[0] / 100.0);
            st.hsv[2] = c01(st.hsv[2] - v[1] / 100.0);
        }
        (SHAPE_HSV_RECTANGLE, _) => st.hsv[0] = c01(st.hsv[0] + v[1] * em / 360.0),
        (SHAPE_HSV_WHEEL, _) if st.wheel_square => {
            st.hsv[1] = c01(st.hsv[1] + v[0] / 100.0);
            st.hsv[2] = c01(st.hsv[2] - v[1] / 100.0);
        }
        (SHAPE_HSV_WHEEL, _) => st.hsv[0] = (st.hsv[0] + (v[0] + v[1]) / 360.0).rem_euclid(1.0),
        (SHAPE_VHS_CIRCLE | SHAPE_OKHSL_CIRCLE, 1) => {
            // The cursor moves by whole units inside the circle.
            let size = parts(registry, p)
                .main
                .and_then(|m| registry.get::<UiRect>(m))
                .map_or(1.0, |r| r.size[0].max(1.0));
            let r = size * 0.5;
            let (h, s) = if cp.shape == SHAPE_VHS_CIRCLE {
                (st.hsv[0], st.hsv[1])
            } else {
                (st.okhsl[0], st.okhsl[1])
            };
            let a = h * std::f32::consts::TAU;
            let mut q = [a.cos() * s * r + v[0], a.sin() * s * r + v[1]];
            let len = (q[0] * q[0] + q[1] * q[1]).sqrt();
            if len > r {
                q = q.map(|x| x * r / len);
            }
            let s = ((q[0] * q[0] + q[1] * q[1]).sqrt() / r).clamp(0.0, 1.0);
            let h = if s > 0.0 {
                q[1].atan2(q[0]).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU
            } else {
                h
            };
            st.hsv[0] = h;
            st.hsv[1] = s;
            st.okhsl[0] = h;
            st.okhsl[1] = s;
        }
        (SHAPE_VHS_CIRCLE, _) => st.hsv[2] = c01(st.hsv[2] - v[1] * em / 100.0),
        (SHAPE_OKHSL_CIRCLE, _) => st.okhsl[2] = c01(st.okhsl[2] - v[1] * em / 100.0),
        (SHAPE_OK_HS_RECTANGLE, 1) => {
            st.okhsl[0] = c01(st.okhsl[0] + v[0] / 100.0);
            st.okhsl[1] = c01(st.okhsl[1] - v[1] / 100.0);
        }
        (SHAPE_OK_HS_RECTANGLE, _) => st.okhsl[2] = c01(st.okhsl[2] + v[1] * em / 360.0),
        (SHAPE_OK_HL_RECTANGLE, 1) => {
            st.okhsl[0] = c01(st.okhsl[0] + v[0] / 100.0);
            st.okhsl[2] = c01(st.okhsl[2] - v[1] / 100.0);
        }
        (SHAPE_OK_HL_RECTANGLE, _) => st.okhsl[1] = c01(st.okhsl[1] + v[1] * em / 360.0),
        _ => return,
    }
    set_state(registry, p, st);
    apply_shape(registry, p, cause);
}

/// The actions a shape control consumes: the arrows, `ui_accept` and `ui_cancel` while cursor
/// editing, else `ui_accept` (and the wheel's `ui_up` / `ui_down` between ring and square).
fn shape_consumes(registry: &mut Registry, p: Entity) {
    let x = parts(registry, p);
    let st = state(registry, p);
    let cp = picker(registry, p);
    let text: &[u8] = if st.cursor_editing {
        b"ui_left\nui_right\nui_up\nui_down\nui_accept\nui_cancel"
    } else if cp.shape == SHAPE_HSV_WHEEL {
        if st.wheel_square {
            b"ui_accept\nui_up"
        } else {
            b"ui_accept\nui_down"
        }
    } else {
        b"ui_accept"
    };
    let id = registry.register_blob(CONSUMES);
    for e in [x.main, x.bar].into_iter().flatten() {
        if registry.blob(e, id).unwrap_or_default() != text {
            registry.set_blob(e, id, text.to_vec());
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The eyedropper.

/// Starts picking a colour from the screen for picker `p` (Godot's legacy screen picker): a
/// full-screen popup samples the last frame under the pointer, moving the colour live; a left
/// press keeps it (`color_changed`), a right press or `ui_cancel` puts the old one back.
pub fn start_eyedropper(registry: &mut Registry, p: Entity) {
    let mut x = parts(registry, p);
    if x.eyedropper.is_some_and(|e| registry.contains(e)) {
        return;
    }
    let mut st = state(registry, p);
    st.pre_pick = picker(registry, p).color;
    st.picking = true;
    set_state(registry, p, st);
    let w = spawn(registry, "popup", None).expect("the popup kind is built in");
    registry.get_mut::<UiWindow>(w).unwrap().owner = Some(p);
    let e = spawn(registry, "control", Some(w)).expect("a popup is a node");
    registry.get_mut::<UiPlace>(e).unwrap().anchors = [0.0, 0.0, 1.0, 1.0];
    registry.get_mut::<UiMouse>(e).unwrap().cursor = CURSOR_CROSS;
    let frame = luna_renderer::renderer_handle(registry)
        .and_then(|h| h.with(|r| r.read_frame()))
        .and_then(Result::ok);
    let (size, pixels) = frame.map_or(([0, 0], vec![]), |f| ([f.width, f.height], f.rgba));
    let dropper = UiColorEyedropper {
        picker: Some(p),
        size,
    };
    registry.insert(e, (dropper, UiInputLog {}));
    let id = registry.register_blob(CAPTURE_BLOB);
    registry.set_blob(e, id, pixels);
    x.eyedropper = Some(w);
    registry.insert(p, (x,));
    let screen = screen_root(registry)
        .and_then(|r| registry.get::<UiRoot>(r))
        .map_or([0.0; 2], |r| r.size);
    overlay::popup(registry, w, [0.0, 0.0, screen[0], screen[1]]).expect("a window root");
}

/// The colour of the captured frame at `at` (logical units of the screen), if any.
pub fn eyedropper_sample(registry: &Registry, e: Entity, at: [f32; 2]) -> Option<Rgba> {
    let d = registry.get::<UiColorEyedropper>(e)?;
    // The popup root has the screen's scale.
    let scale = tree::parent(registry, e)
        .and_then(|w| registry.get::<UiRoot>(w))
        .map(|r| r.scale)
        .filter(|&s| s > 0.0)
        .unwrap_or(1.0);
    let [w, h] = d.size;
    let x = (at[0] * scale).floor();
    let y = (at[1] * scale).floor();
    if x < 0.0 || y < 0.0 || x as u32 >= w || y as u32 >= h {
        return None;
    }
    let id = registry.blob_id(CAPTURE_BLOB)?;
    let px = registry.blob(e, id)?;
    let i = (y as usize * w as usize + x as usize) * 4;
    let c = px.get(i..i + 4)?;
    Some([c[0], c[1], c[2], c[3]].map(|b| b as f32 / 255.0))
}

fn eyedropper_input(
    registry: &mut Registry,
    p: Entity,
    e: Entity,
    ev: &events::UiEvent,
    payload: &[u8],
) {
    let Some(r) = record(payload) else {
        return;
    };
    let at = [ev.f[0] as f32, ev.f[1] as f32];
    match r.kind {
        INPUT_POINTER_MOVED => {
            if let Some(c) = eyedropper_sample(registry, e, at) {
                take_color(registry, p, c, true);
            }
        }
        INPUT_MOUSE_BUTTON if pressed(&r) => match button_name(registry, &r).as_str() {
            "Left" => {
                if let Some(c) = eyedropper_sample(registry, e, at) {
                    take_color(registry, p, c, true);
                }
                end_eyedropper(registry, p, Some(true), ev.cause);
            }
            "Right" => end_eyedropper(registry, p, Some(false), ev.cause),
            _ => {}
        },
        _ => {}
    }
}

/// Ends picking: `keep` the colour (`color_changed`), or put the old one back (`Some(false)`,
/// or `None` when the popup closed: kept unless canceled).
fn end_eyedropper(registry: &mut Registry, p: Entity, keep: Option<bool>, cause: u32) {
    let mut x = parts(registry, p);
    let mut st = state(registry, p);
    if !st.picking {
        return;
    }
    let w = x.eyedropper.take();
    let canceled = w.is_some_and(|w| {
        registry
            .get::<overlay::UiWindowState>(w)
            .map(|s| s.hide_reason)
            == Some(overlay::HIDE_REASON_CANCELED)
    });
    st.picking = false;
    set_state(registry, p, st);
    registry.insert(p, (x,));
    if keep.unwrap_or(!canceled) {
        color_changed(registry, p, cause);
    } else {
        take_color(registry, p, st.pre_pick, true);
    }
    if let Some(w) = w.filter(|&w| registry.contains(w)) {
        registry.despawn(w);
    }
}

/// The eyedropper node of popup `w`, when `w` is an eyedropper's popup.
fn window_eyedropper(registry: &Registry, w: Entity) -> Option<Entity> {
    registry.get::<UiWindow>(w)?;
    tree::children(registry, w)
        .into_iter()
        .find(|&k| registry.get::<UiColorEyedropper>(k).is_some())
}

// ---------------------------------------------------------------------------------------------
// The colour picker button.

fn popup_button(registry: &Registry, w: Entity) -> Option<Entity> {
    let b = registry.get::<UiWindow>(w)?.owner?;
    (registry.get::<UiColorPickerButton>(b)?.popup == Some(w)).then_some(b)
}

fn button_of_picker(registry: &Registry, p: Entity) -> Option<Entity> {
    let w = tree::parent(registry, p)?;
    let b = popup_button(registry, w)?;
    (registry.get::<UiColorPickerButton>(b)?.picker == Some(p)).then_some(b)
}

/// The picker and popup of colour picker button `b`, made on first use (Godot's `get_picker`,
/// `get_popup`; emits `picker_created`).
pub fn button_picker(registry: &mut Registry, b: Entity) -> Result<(Entity, Entity), String> {
    let bt = registry
        .get::<UiColorPickerButton>(b)
        .copied()
        .ok_or_else(|| format!("entity {} is no colour picker button", b.to_bits()))?;
    if let (Some(p), Some(w)) = (bt.picker, bt.popup)
        && registry.contains(p)
        && registry.contains(w)
    {
        return Ok((p, w));
    }
    let w = spawn(registry, "popup_panel", None)?;
    registry.get_mut::<UiWindow>(w).unwrap().owner = Some(b);
    let p = spawn(registry, "color_picker", Some(w))?;
    let cp = registry.get_mut::<UiColorPicker>(p).unwrap();
    cp.color = bt.color;
    cp.edit_alpha = bt.edit_alpha;
    cp.edit_intensity = bt.edit_intensity;
    cp.display_old_color = true;
    let x = registry.get_mut::<UiColorPickerButton>(b).unwrap();
    x.picker = Some(p);
    x.popup = Some(w);
    x.shown = bt.color;
    let ev = events::event(registry, "picker_created", CAUSE_API, b);
    events::emit(registry, ev, &[]);
    Ok((p, w))
}

/// Godot's `ColorPickerButton::pressed`: opens the popup below the button, unless it was open.
fn button_pressed(registry: &mut Registry, b: Entity, _cause: u32) {
    let bt = *registry.get::<UiColorPickerButton>(b).unwrap();
    if bt
        .popup
        .is_some_and(|w| registry.contains(w) && overlay::is_shown(registry, w))
    {
        return;
    }
    let Ok((p, w)) = button_picker(registry, b) else {
        return;
    };
    let c = registry.get::<UiColorPickerButton>(b).unwrap().color;
    registry.get_mut::<UiColorPicker>(p).unwrap().old_color = c;
    registry.get_mut::<UiColorPickerButton>(b).unwrap().placing = true;
    let g = registry.get::<UiGlobal>(b).map_or([0.0; 6], |g| g.xform);
    let size = registry.get::<UiRect>(b).map_or([0.0; 2], |r| r.size);
    overlay::popup(registry, w, [g[4], g[5] + size[1], 0.0, 0.0]).expect("a window root");
    button::set_pressed_silent(registry, b, true);
}

/// Godot's `_modal_closed`: a canceled popup puts the old colour back (`color_changed`), then the
/// button emits `popup_closed` and reads released.
fn popup_closed(registry: &mut Registry, b: Entity, cause: u32) {
    let bt = *registry.get::<UiColorPickerButton>(b).unwrap();
    let canceled = bt.popup.is_some_and(|w| {
        registry
            .get::<overlay::UiWindowState>(w)
            .map(|s| s.hide_reason)
            == Some(overlay::HIDE_REASON_CANCELED)
    });
    if canceled && let Some(p) = bt.picker.filter(|&p| registry.contains(p)) {
        let old = picker(registry, p).old_color;
        registry.get_mut::<UiColorPicker>(p).unwrap().color = old;
        let x = registry.get_mut::<UiColorPickerButton>(b).unwrap();
        x.color = old;
        x.shown = old;
        let mut ev = events::event(registry, "color_changed", cause, b);
        ev.f = old.map(f64::from);
        events::emit(registry, ev, &[]);
    }
    let ev = events::event(registry, "popup_closed", cause, b);
    events::emit(registry, ev, &[]);
    button::set_pressed_silent(registry, b, false);
}

/// A button colour written from outside reaches its picker (Godot's `set_pick_color`), and so
/// do its alpha and intensity toggles.
fn sync_button(registry: &mut Registry, b: Entity) {
    let bt = *registry.get::<UiColorPickerButton>(b).unwrap();
    if let Some(p) = bt.picker.filter(|&p| registry.contains(p)) {
        edit::<UiColorPicker>(registry, p, |cp| {
            if bt.color != bt.shown {
                cp.color = bt.color;
            }
            cp.edit_alpha = bt.edit_alpha;
            cp.edit_intensity = bt.edit_intensity;
        });
    }
    if bt.color != bt.shown {
        registry.get_mut::<UiColorPickerButton>(b).unwrap().shown = bt.color;
    }
}

/// Popups of colour picker buttons that are gone are despawned.
fn drop_orphans(registry: &mut Registry) {
    for (w, win) in all::<UiWindow>(registry) {
        let Some(o) = win.owner else { continue };
        let orphan = !registry.contains(o)
            && tree::children(registry, w).iter().any(|&k| {
                registry.get::<UiColorPicker>(k).is_some()
                    || registry.get::<UiColorEyedropper>(k).is_some()
            });
        if orphan {
            registry.despawn(w);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// After layout: placement and drawing.

/// After layout: places opening popups below their buttons, keeps the shape controls' consumed
/// keys and writes the drawing of shapes, sliders, sample, swatches and buttons.
pub(crate) fn after_layout(registry: &mut Registry) {
    let buttons = nodes::<UiColorPickerButton>(registry);
    let pickers = nodes::<UiColorPicker>(registry);
    if buttons.is_empty() && pickers.is_empty() {
        return;
    }
    drop_orphans(registry);
    for (b, bt) in buttons {
        if !registry.contains(b) {
            continue;
        }
        if bt.placing {
            place_popup(registry, b, bt);
        }
        draw_button(registry, b, bt);
    }
    for (p, _) in pickers {
        if registry.get::<UiColorPickerParts>(p).is_none() {
            continue;
        }
        shape_consumes(registry, p);
        draw_picker(registry, p);
    }
}

/// Godot's popup position: centred under the button, above it when it does not fit below and
/// the button is in the bottom half.
fn place_popup(registry: &mut Registry, b: Entity, bt: UiColorPickerButton) {
    registry.get_mut::<UiColorPickerButton>(b).unwrap().placing = false;
    let Some(w) = bt.popup.filter(|&w| registry.contains(w)) else {
        return;
    };
    let min = overlay::window_min_size(registry, w);
    let g = registry.get::<UiGlobal>(b).map_or([0.0; 6], |g| g.xform);
    let size = registry.get::<UiRect>(b).map_or([0.0; 2], |r| r.size);
    let screen = screen_root(registry)
        .and_then(|r| registry.get::<UiRoot>(r))
        .map_or([0.0; 2], |r| r.size);
    let x = g[4] + size[0] * 0.5 - min[0] * 0.5;
    let below = g[5] + size[1];
    let y = if below + min[1] > screen[1] && 2.0 * g[5] + size[1] > screen[1] {
        g[5] - min[1]
    } else {
        below
    };
    let mut s = overlay::window_state(registry, w);
    s.request = [x, y, min[0].max(1.0), min[1].max(1.0)];
    overlay::set_window_state(registry, w, s);
}

fn set_drawing(registry: &mut Registry, e: Option<Entity>, list: &DrawList) {
    let Some(e) = e else { return };
    let id = registry.register_blob(crate::draw::DRAW_BLOB);
    if registry.blob(e, id).unwrap_or_default() != list.to_bytes() {
        set_draw(registry, e, list);
    }
}

fn size_of_node(registry: &Registry, e: Option<Entity>) -> [f32; 2] {
    e.and_then(|e| registry.get::<UiRect>(e))
        .map_or([0.0; 2], |r| r.size)
}

fn focus_visible(registry: &Registry, e: Option<Entity>) -> bool {
    e.and_then(|e| registry.get::<UiState>(e))
        .is_some_and(|s| s.flags & STATE_FOCUS_VISIBLE != 0)
}

fn opaque(c: Rgba) -> Rgba {
    [c[0], c[1], c[2], 1.0]
}

fn quad(list: &mut DrawList, r: [f32; 4], c: [Rgba; 4]) {
    let [x, y, w, h] = r;
    list.polygon(
        &[[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
        &c,
        &[],
        None,
    );
}

/// A grid of quads over `r` whose corners take `f(u, v)` (u, v in 0..1).
fn grid(list: &mut DrawList, r: [f32; 4], n: [usize; 2], f: impl Fn(f32, f32) -> Rgba) {
    for j in 0..n[1] {
        for i in 0..n[0] {
            let (u0, u1) = (i as f32 / n[0] as f32, (i + 1) as f32 / n[0] as f32);
            let (v0, v1) = (j as f32 / n[1] as f32, (j + 1) as f32 / n[1] as f32);
            let cell = [
                r[0] + u0 * r[2],
                r[1] + v0 * r[3],
                (u1 - u0) * r[2],
                (v1 - v0) * r[3],
            ];
            quad(list, cell, [f(u0, v0), f(u1, v0), f(u1, v1), f(u0, v1)]);
        }
    }
}

/// Godot's `draw_cursor`: the cursor background tinted with the colour, then the cursor.
fn cursor(registry: &Registry, p: Entity, list: &mut DrawList, at: [f32; 2], c: Rgba) {
    for (name, tint) in [("picker_cursor_bg", opaque(c)), ("picker_cursor", [1.0; 4])] {
        if let Some(t) = icon(registry, p, name, "") {
            let s = texture_size(registry, Some(t));
            list.texture(t, [at[0] - s[0] * 0.5, at[1] - s[1] * 0.5], tint);
        }
    }
}

/// Godot's `draw_focus_rect` and `draw_focus_circle`.
fn focus(
    registry: &Registry,
    p: Entity,
    e: Option<Entity>,
    list: &mut DrawList,
    r: [f32; 4],
    circle: bool,
) {
    if !focus_visible(registry, e) {
        return;
    }
    if !state(registry, p).cursor_editing {
        let c = match resolve(
            registry,
            p,
            style::DATA_COLOR,
            "focused_not_editing_cursor_color",
            "",
        ) {
            ThemeValue::Color(c) => c,
            _ => [1.0, 1.0, 1.0, 0.275],
        };
        if circle {
            list.circle(
                [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5],
                r[2] * 0.5,
                c,
                true,
                -1.0,
                true,
            );
        } else {
            list.rect(r, c, true, -1.0, false);
        }
    }
    let name = if circle {
        "picker_focus_circle"
    } else {
        "picker_focus_rectangle"
    };
    if let Some(sb) = resolve(registry, p, DATA_STYLEBOX, name, "").entity() {
        list.style_box(sb, r);
    }
}

const SEGMENTS: usize = 96;

fn draw_picker(registry: &mut Registry, p: Entity) {
    let cp = picker(registry, p);
    let st = state(registry, p);
    let x = parts(registry, p);
    let hue_texture = icon(registry, p, "color_hue", "");
    // The shape's controls.
    let ms = size_of_node(registry, x.main);
    let bs = size_of_node(registry, x.bar);
    let mut main = DrawList::new();
    let mut bar = DrawList::new();
    let [h, s, v] = st.hsv;
    let [oh, os, ol] = st.okhsl;
    let color = cp.color;
    let line = |l: &mut DrawList, y: f32, w: f32, c: Rgba| {
        l.line([0.0, y], [w, y], c, -1.0, false);
    };
    match cp.shape {
        SHAPE_HSV_RECTANGLE => {
            let r = [0.0, 0.0, ms[0], ms[1]];
            sv_square(&mut main, r, h);
            focus(registry, p, x.main, &mut main, r, false);
            cursor(
                registry,
                p,
                &mut main,
                [s.clamp(0.0, 1.0) * ms[0], (1.0 - v).clamp(0.0, 1.0) * ms[1]],
                color,
            );
            if let Some(t) = hue_texture {
                bar.texture_rect(t, [0.0, 0.0, bs[0], bs[1]], false, [1.0; 4], true);
            }
            focus(
                registry,
                p,
                x.bar,
                &mut bar,
                [0.0, 0.0, bs[0], bs[1]],
                false,
            );
            line(
                &mut bar,
                h * bs[1],
                bs[0],
                inverted(from_hsv(h, 1.0, 1.0, 1.0)),
            );
        }
        SHAPE_HSV_WHEEL => {
            let c = [ms[0] * 0.5, ms[1] * 0.5];
            let (ro, ri) = (ms[0] * 0.5, ms[0] * WHEEL_RADIUS);
            for i in 0..SEGMENTS {
                let (a0, a1) = (i as f32 / SEGMENTS as f32, (i + 1) as f32 / SEGMENTS as f32);
                let pt = |a: f32, r: f32| {
                    let t = a * std::f32::consts::TAU;
                    [c[0] + t.cos() * r, c[1] + t.sin() * r]
                };
                let (c0, c1) = (from_hsv(a0, 1.0, 1.0, 1.0), from_hsv(a1, 1.0, 1.0, 1.0));
                main.polygon(
                    &[pt(a0, ri), pt(a0, ro), pt(a1, ro), pt(a1, ri)],
                    &[c0, c0, c1, c1],
                    &[],
                    None,
                );
            }
            let half = ms[0] * std::f32::consts::FRAC_1_SQRT_2 * WHEEL_RADIUS;
            let r = [c[0] - half, c[1] - half, half * 2.0, half * 2.0];
            sv_square(&mut main, r, h);
            focus(
                registry,
                p,
                x.main,
                &mut main,
                if st.wheel_square {
                    r
                } else {
                    [0.0, 0.0, ms[0], ms[1]]
                },
                !st.wheel_square,
            );
            cursor(
                registry,
                p,
                &mut main,
                [r[0] + s * r[2], r[1] + (1.0 - v) * r[3]],
                color,
            );
            let a = h * std::f32::consts::TAU;
            let rr = (0.84 + 0.16 * 0.5) * c[0];
            if let Some(t) = icon(registry, p, "picker_cursor", "") {
                let ts = texture_size(registry, Some(t));
                main.texture(
                    t,
                    [
                        c[0] + a.cos() * rr - ts[0] * 0.5,
                        c[1] + a.sin() * rr - ts[1] * 0.5,
                    ],
                    [1.0; 4],
                );
            }
        }
        SHAPE_VHS_CIRCLE | SHAPE_OKHSL_CIRCLE => {
            let c = [ms[0] * 0.5, ms[1] * 0.5];
            let ok = cp.shape == SHAPE_OKHSL_CIRCLE;
            let rings = if ok { 8 } else { 1 };
            let at = |a: f32, d: f32| -> Rgba {
                if ok {
                    from_ok_hsl(a, d, ol, 1.0)
                } else {
                    let w = from_hsv(a, 1.0, 1.0, 1.0);
                    std::array::from_fn(|i| {
                        if i == 3 {
                            1.0
                        } else {
                            (1.0 + (w[i] - 1.0) * d) * v
                        }
                    })
                }
            };
            for i in 0..SEGMENTS {
                let (a0, a1) = (i as f32 / SEGMENTS as f32, (i + 1) as f32 / SEGMENTS as f32);
                for j in 0..rings {
                    let (d0, d1) = (j as f32 / rings as f32, (j + 1) as f32 / rings as f32);
                    let pt = |a: f32, d: f32| {
                        let t = a * std::f32::consts::TAU;
                        [c[0] + t.cos() * d * c[0], c[1] + t.sin() * d * c[0]]
                    };
                    // The innermost ring is a fan: a polygon with a repeated point draws nothing.
                    if j == 0 {
                        main.polygon(
                            &[pt(a0, 0.0), pt(a0, d1), pt(a1, d1)],
                            &[at(a0, 0.0), at(a0, d1), at(a1, d1)],
                            &[],
                            None,
                        );
                    } else {
                        main.polygon(
                            &[pt(a0, d0), pt(a0, d1), pt(a1, d1), pt(a1, d0)],
                            &[at(a0, d0), at(a0, d1), at(a1, d1), at(a1, d0)],
                            &[],
                            None,
                        );
                    }
                }
            }
            focus(
                registry,
                p,
                x.main,
                &mut main,
                [0.0, 0.0, ms[0], ms[1]],
                true,
            );
            let (ch, cs) = if ok { (oh, os) } else { (h, s) };
            let a = ch * std::f32::consts::TAU;
            cursor(
                registry,
                p,
                &mut main,
                [c[0] + a.cos() * c[0] * cs, c[1] + a.sin() * c[0] * cs],
                color,
            );
            let r = [0.0, 0.0, bs[0], bs[1]];
            if ok {
                vertical3(
                    &mut bar,
                    r,
                    [
                        from_ok_hsl(oh, os, 1.0, 1.0),
                        from_ok_hsl(oh, os, 0.5, 1.0),
                        from_ok_hsl(oh, os, 0.0, 1.0),
                    ],
                );
                focus(registry, p, x.bar, &mut bar, r, false);
                line(
                    &mut bar,
                    (1.0 - ol) * bs[1],
                    bs[0],
                    inverted(from_ok_hsl(oh, 1.0, ol, 1.0)),
                );
            } else {
                let top = from_hsv(h, s, 1.0, 1.0);
                let black = [0.0, 0.0, 0.0, 1.0];
                quad(&mut bar, r, [top, top, black, black]);
                focus(registry, p, x.bar, &mut bar, r, false);
                line(
                    &mut bar,
                    (1.0 - v) * bs[1],
                    bs[0],
                    inverted(from_hsv(h, 1.0, v, 1.0)),
                );
            }
        }
        SHAPE_OK_HS_RECTANGLE | SHAPE_OK_HL_RECTANGLE => {
            let hs = cp.shape == SHAPE_OK_HS_RECTANGLE;
            let r = [0.0, 0.0, ms[0], ms[1]];
            grid(&mut main, r, [24, 12], |u, w| {
                if hs {
                    from_ok_hsl(u, 1.0 - w, ol, 1.0)
                } else {
                    from_ok_hsl(u, os, 1.0 - w, 1.0)
                }
            });
            focus(registry, p, x.main, &mut main, r, false);
            let y = if hs { 1.0 - os } else { 1.0 - ol };
            cursor(registry, p, &mut main, [oh * ms[0], y * ms[1]], color);
            let r = [0.0, 0.0, bs[0], bs[1]];
            let col = |t: f32| {
                if hs {
                    from_ok_hsl(oh, os, t, 1.0)
                } else {
                    from_ok_hsl(oh, t, ol, 1.0)
                }
            };
            vertical3(&mut bar, r, [col(1.0), col(0.5), col(0.0)]);
            focus(registry, p, x.bar, &mut bar, r, false);
            let t = if hs { ol } else { os };
            line(&mut bar, (1.0 - t) * bs[1], bs[0], inverted(col(t)));
        }
        _ => {}
    }
    set_drawing(registry, x.main, &main);
    set_drawing(registry, x.bar, &bar);
    // Slider gradients, in a band along the top (Godot's `slider_draw`).
    let band = 16.0 * base_scale(registry);
    for i in [0, 1, 2, 4] {
        let Some(sl) = x.slider[i] else { continue };
        let w = size_of_node(registry, Some(sl))[0];
        let r = [0.0, 0.0, w, band];
        let mut l = DrawList::new();
        if i == 4 {
            if let Some(bg) = icon(registry, p, "sample_bg", "") {
                l.texture_rect(bg, r, true, [1.0; 4], false);
            }
            let n = st.normalized;
            hquad(&mut l, r, [n[0], n[1], n[2], 0.0], [n[0], n[1], n[2], 1.0]);
        } else if cp.colorize_sliders {
            slider_gradient(registry, p, &mut l, &cp, &st, i, r, hue_texture);
        }
        set_drawing(registry, Some(sl), &l);
    }
    // The sample.
    let ss = size_of_node(registry, x.sample);
    let mut l = DrawList::new();
    let bg = icon(registry, p, "sample_bg", "");
    let over = icon(registry, p, "overbright_indicator", "");
    let h95 = ss[1] * 0.95;
    let new = if cp.display_old_color {
        let old = [0.0, 0.0, ss[0] * 0.5, h95];
        if cp.old_color[3] < 1.0
            && let Some(bg) = bg
        {
            l.texture_rect(bg, old, true, [1.0; 4], false);
        }
        l.rect(old, cp.old_color, true, -1.0, false);
        if !near(cp.old_color, color)
            && let Some(t) = icon(registry, p, "sample_revert", "")
        {
            let ts = texture_size(registry, Some(t));
            let lum = 0.75 + (luminance(cp.old_color) - 0.75) * cp.old_color[3];
            let tint = if lum < 0.455 {
                [1.0; 4]
            } else {
                [0.01, 0.01, 0.01, 1.0]
            };
            l.texture(
                t,
                [old[2] * 0.5 - ts[0] * 0.5, old[3] * 0.5 - ts[1] * 0.5],
                tint,
            );
        }
        if overbright(color)
            && let Some(t) = over
        {
            l.texture(t, [0.0, 0.0], [1.0; 4]);
        }
        [ss[0] * 0.5, 0.0, ss[0] * 0.5, h95]
    } else {
        [0.0, 0.0, ss[0], h95]
    };
    if color[3] < 1.0
        && let Some(bg) = bg
    {
        l.texture_rect(bg, new, true, [1.0; 4], false);
    }
    l.rect(new, color, true, -1.0, false);
    if overbright(color)
        && let Some(t) = over
    {
        l.texture(t, [ss[0] * 0.5, 0.0], [1.0; 4]);
    }
    set_drawing(registry, x.sample, &l);
    if let Some(sample) = x.sample {
        let mode = if cp.display_old_color && !near(cp.old_color, color) {
            FOCUS_ALL
        } else {
            FOCUS_NONE
        };
        if registry.get::<UiFocus>(sample).unwrap().mode != mode {
            registry.get_mut::<UiFocus>(sample).unwrap().mode = mode;
        }
    }
    // Swatches: square, sized so nine fill the picker's width.
    let min_w = registry.get::<UiMeasure>(p).map_or(0.0, |m| m.min[0]);
    let sep = x.presets.map_or(4.0, |g| {
        match resolve(registry, g, DATA_CONSTANT, "h_separation", "") {
            ThemeValue::Constant(v) => v as f32,
            _ => 4.0,
        }
    });
    let side = ((min_w - sep * (PRESET_COLUMNS as f32 - 1.0)) / PRESET_COLUMNS as f32)
        .floor()
        .max(0.0);
    if let Some(a) = x.add_preset {
        min_size(registry, a, [side, side]);
    }
    for c in [x.presets, x.recents].into_iter().flatten() {
        for k in tree::children(registry, c) {
            if registry.get::<UiColorSwatch>(k).is_some() {
                min_size(registry, k, [side, side]);
                draw_swatch(registry, p, k);
            }
        }
    }
}

fn near(a: Rgba, b: Rgba) -> bool {
    (0..4).all(|i| (a[i] - b[i]).abs() < 1e-5)
}

/// Godot's SV square: white to black down, then the hue from transparent to opaque across.
fn sv_square(list: &mut DrawList, r: [f32; 4], h: f32) {
    let (white, black) = ([1.0; 4], [0.0, 0.0, 0.0, 1.0]);
    quad(list, r, [white, white, black, black]);
    let top = from_hsv(h, 1.0, 1.0, 1.0);
    let bottom = from_hsv(h, 1.0, 0.0, 1.0);
    let clear = |c: Rgba| [c[0], c[1], c[2], 0.0];
    quad(list, r, [clear(top), top, bottom, clear(bottom)]);
}

/// Three colours from the top through the middle to the bottom of `r`.
fn vertical3(list: &mut DrawList, r: [f32; 4], c: [Rgba; 3]) {
    let half = r[3] * 0.5;
    quad(list, [r[0], r[1], r[2], half], [c[0], c[0], c[1], c[1]]);
    quad(
        list,
        [r[0], r[1] + half, r[2], half],
        [c[1], c[1], c[2], c[2]],
    );
}

/// `from` on the left to `to` on the right of `r`.
fn hquad(list: &mut DrawList, r: [f32; 4], from: Rgba, to: Rgba) {
    quad(list, r, [from, to, to, from]);
}

/// Godot's mode slider gradients (`ColorMode*::slider_draw`).
#[allow(clippy::too_many_arguments)]
fn slider_gradient(
    registry: &Registry,
    _p: Entity,
    l: &mut DrawList,
    cp: &UiColorPicker,
    st: &UiColorPickerState,
    i: usize,
    r: [f32; 4],
    hue: Option<Entity>,
) {
    let n = st.normalized;
    match cp.mode {
        MODE_RGB | MODE_LINEAR => {
            let mut a = n;
            let mut b = n;
            a[3] = 1.0;
            b[3] = 1.0;
            if cp.mode == MODE_RGB {
                a[i] = 0.0;
                b[i] = 1.0;
                hquad(l, r, a, b);
            } else {
                // Interpolated in linear space: a few stops.
                let lin = srgb_to_linear(a);
                let at = |t: f32| {
                    let mut c = lin;
                    c[i] = t;
                    linear_to_srgb(c)
                };
                for k in 0..8 {
                    let (t0, t1) = (k as f32 / 8.0, (k + 1) as f32 / 8.0);
                    let cell = [r[0] + t0 * r[2], r[1], (t1 - t0) * r[2], r[3]];
                    hquad(l, cell, at(t0), at(t1));
                }
            }
        }
        MODE_HSV => {
            let [h, s, v] = st.hsv;
            match i {
                0 => {
                    l.rect(r, [v, v, v, 1.0], true, -1.0, false);
                    if let Some(t) = hue {
                        l.texture_rect(t, r, false, [v, v, v, s], false);
                    }
                }
                1 => hquad(l, r, from_hsv(h, 0.0, v, 1.0), from_hsv(h, 1.0, v, 1.0)),
                _ => hquad(l, r, [0.0, 0.0, 0.0, 1.0], from_hsv(h, s, 1.0, 1.0)),
            }
        }
        _ => {
            let [h, s, lt] = st.okhsl;
            match i {
                0 => {
                    for k in 0..6 {
                        let (t0, t1) = (k as f32 / 6.0, (k + 1) as f32 / 6.0);
                        let cell = [r[0] + t0 * r[2], r[1], (t1 - t0) * r[2], r[3]];
                        hquad(
                            l,
                            cell,
                            from_ok_hsl(t0, s, lt, 1.0),
                            from_ok_hsl(t1, s, lt, 1.0),
                        );
                    }
                }
                1 => hquad(
                    l,
                    r,
                    from_ok_hsl(h, 0.0, lt, 1.0),
                    from_ok_hsl(h, 1.0, lt, 1.0),
                ),
                _ => {
                    let half = [r[0], r[1], r[2] * 0.5, r[3]];
                    hquad(l, half, [0.0, 0.0, 0.0, 1.0], from_ok_hsl(h, s, 0.5, 1.0));
                    let half = [r[0] + r[2] * 0.5, r[1], r[2] * 0.5, r[3]];
                    hquad(
                        l,
                        half,
                        from_ok_hsl(h, s, 0.5, 1.0),
                        from_ok_hsl(h, s, 1.0, 1.0),
                    );
                }
            }
        }
    }
    let _ = registry;
}

/// Godot's `ColorPresetButton` drawing: the `preset_fg` box filled with the colour, its bottom
/// border white while pressed, over the checkerboard when the colour is translucent.
fn draw_swatch(registry: &mut Registry, p: Entity, s: Entity) {
    let sw = *registry.get::<UiColorSwatch>(s).unwrap();
    let size = size_of_node(registry, Some(s));
    let r = [0.0, 0.0, size[0], size[1]];
    let fg = resolve(registry, p, DATA_STYLEBOX, "preset_fg", "ColorPresetButton").entity();
    let flat = fg
        .and_then(|f| registry.get::<style::UiStyleBoxFlat>(f))
        .copied();
    let radii = flat.map_or([0.0; 4], |f| f.corner_radii.map(|x| x as f32));
    let on = button::is_pressed(registry, s);
    let border = if on { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] };
    let mut l = DrawList::new();
    if sw.color[3] < 1.0 {
        l.rounded_box(r, radii, [0.0; 4], [1.0; 4], border, true, false);
        if let Some(bg) = icon(registry, p, "preset_bg", "ColorPresetButton") {
            let m = fg
                .and_then(|f| StyleBox::get(registry, f))
                .map_or([0.0; 4], |b| [0, 1, 2, 3].map(|i| b.margin(i)));
            l.texture_rect(
                bg,
                [m[0], m[1], size[0] - m[0] - m[2], size[1] - m[1] - m[3]],
                true,
                [1.0; 4],
                false,
            );
        }
    }
    l.rounded_box(
        r,
        radii,
        [0.0, 0.0, 0.0, 2.0],
        sw.color,
        border,
        true,
        false,
    );
    if focus_visible(registry, Some(s))
        && let Some(f) = resolve(
            registry,
            p,
            DATA_STYLEBOX,
            "preset_focus",
            "ColorPresetButton",
        )
        .entity()
    {
        l.style_box(f, r);
    }
    if overbright(sw.color)
        && let Some(t) = icon(registry, p, "overbright_indicator", "ColorPresetButton")
    {
        l.texture(t, [0.0, 0.0], [1.0; 4]);
    }
    set_drawing(registry, Some(s), &l);
}

/// Godot's `ColorPickerButton::_notification(DRAW)`: the colour over the checkerboard inside
/// the `normal` box's content rect, and the overbright mark.
fn draw_button(registry: &mut Registry, b: Entity, bt: UiColorPickerButton) {
    let size = size_of_node(registry, Some(b));
    let normal = resolve(registry, b, DATA_STYLEBOX, "normal", "").entity();
    let m = normal
        .and_then(|n| StyleBox::get(registry, n))
        .map_or([0.0; 4], |sb| [0, 1, 2, 3].map(|i| sb.margin(i)));
    let r = [m[0], m[1], size[0] - m[0] - m[2], size[1] - m[1] - m[3]];
    let mut l = DrawList::new();
    if let Some(bg) = icon(registry, b, "bg", "") {
        l.texture_rect(bg, r, true, [1.0; 4], false);
    }
    l.rect(r, bt.color, true, -1.0, false);
    if overbright(bt.color)
        && let Some(t) = icon(registry, b, "overbright_indicator", "ColorPicker")
    {
        l.texture(t, [m[0], m[1]], [1.0; 4]);
    }
    set_drawing(registry, Some(b), &l);
}
