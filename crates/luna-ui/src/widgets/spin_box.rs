//! Spin boxes (`spin_box`, Godot's SpinBox): a value range shown in a line edit part
//! `line_edit`, with up and down buttons beside it.
//!
//! - **Text**: the value with the step's decimals, between the `luna-ui::prefix` and
//!   `luna-ui::suffix` blobs while the field is not being edited; `luna.ui` rewrites it when
//!   the value (or the prefix or suffix) changes.
//! - **Commit**: submitting the field, or leaving edit mode other than by `ui_cancel`, reads the
//!   text as a constant arithmetic expression (`10+5`, `2*(3-1)`, `PI`) and sets the value;
//!   text that does not parse is put back.
//! - **Buttons**: a left press steps by the arrow step (held: again after 0.6 s, then every
//!   0.075 s), a right press jumps to the end, a vertical drag from a press adjusts the value,
//!   the wheel steps while the field is being edited.

use luna_ecs::{Entity, Registry, Symbol, component};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, INPUT_WHEEL,
    InputEvent, PLATFORM, PointerState,
};

use super::line_edit::{self, UiLineEdit, UiTextEdit};
use super::range::{UiRange, set as set_range};
use crate::draw::DrawList;
use crate::layout::MeasureFn;
use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_ICON, DATA_STYLEBOX, StyleBox, value};
use crate::text::TEXT_BLOB;
use crate::*;

/// Part name of a spin box's line edit.
pub const LINE_EDIT_PART: &str = "line_edit";
/// Blob of a spin box: the text before its value (Godot's `prefix`).
pub const PREFIX_BLOB: &str = "luna-ui::prefix";
/// Blob of a spin box: the text after its value (Godot's `suffix`).
pub const SUFFIX_BLOB: &str = "luna-ui::suffix";

/// Seconds a held arrow waits before repeating, and between repeats.
const REPEAT_DELAY: f64 = 0.6;
const REPEAT_INTERVAL: f64 = 0.075;

component! {
    /// A spin box (its value is its `UiRange`): the arrows step by `custom_arrow_step` (0: the
    /// range's step), snapped to it with `custom_arrow_round`; `alignment`, `editable` and
    /// `select_all_on_focus` are its line edit's; with `update_on_text_changed` every edit
    /// commits. `luna.ui` writes the rest: the buttons' pressed and hovered states, the held
    /// arrow's next repeat (`repeat_at`, `Time::elapsed`; 0 none), the drag adjusting the value
    /// (`drag_allowed` from a press at `capture`, `drag_enabled` once it moved past 2 units,
    /// from `drag_base` by `drag_diff` units down), the pointer's last point, and whether the
    /// text was committed (`accepted`).
    pub struct UiSpinBox {
        pub custom_arrow_step: f64,
        pub drag_base: f64,
        pub repeat_at: f64,
        pub drag_diff: f32,
        pub capture: [f32; 2],
        pub mouse: [f32; 2],
        pub alignment: u8,
        pub custom_arrow_round: bool,
        pub editable: bool,
        pub select_all_on_focus: bool,
        pub update_on_text_changed: bool,
        pub up_pressed: bool,
        pub down_pressed: bool,
        pub up_hovered: bool,
        pub down_hovered: bool,
        pub drag_allowed: bool,
        pub drag_enabled: bool,
        pub accepted: bool,
    }
}

impl Default for UiSpinBox {
    fn default() -> Self {
        UiSpinBox {
            custom_arrow_step: 0.0,
            drag_base: 0.0,
            repeat_at: 0.0,
            drag_diff: 0.0,
            capture: [0.0; 2],
            mouse: [0.0; 2],
            alignment: text::ALIGN_LEFT,
            custom_arrow_round: false,
            editable: true,
            select_all_on_focus: false,
            update_on_text_changed: false,
            up_pressed: false,
            down_pressed: false,
            up_hovered: false,
            down_hovered: false,
            drag_allowed: false,
            drag_enabled: false,
            accepted: true,
        }
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiSpinBox>();
    registry.register_blob(PREFIX_BLOB);
    registry.register_blob(SUFFIX_BLOB);
}

/// Defines the kind `spin_box` when it is missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "spin_box", "SpinBox") {
        registry.insert(e, (UiRange::default(), UiSpinBox::default()));
    }
}

const ICONS: [&str; 8] = [
    "up",
    "up_hover",
    "up_pressed",
    "up_disabled",
    "down",
    "down_hover",
    "down_pressed",
    "down_disabled",
];

/// The theme items a spin box reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiSpinBox>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_ICON, "up"),
                (DATA_ICON, "up_hover"),
                (DATA_ICON, "up_pressed"),
                (DATA_ICON, "up_disabled"),
                (DATA_ICON, "down"),
                (DATA_ICON, "down_hover"),
                (DATA_ICON, "down_pressed"),
                (DATA_ICON, "down_disabled"),
                (DATA_STYLEBOX, "up_background"),
                (DATA_STYLEBOX, "up_background_hovered"),
                (DATA_STYLEBOX, "up_background_pressed"),
                (DATA_STYLEBOX, "up_background_disabled"),
                (DATA_STYLEBOX, "down_background"),
                (DATA_STYLEBOX, "down_background_hovered"),
                (DATA_STYLEBOX, "down_background_pressed"),
                (DATA_STYLEBOX, "down_background_disabled"),
                (DATA_STYLEBOX, "up_down_buttons_separator"),
                (DATA_STYLEBOX, "field_and_buttons_separator"),
                (DATA_COLOR, "up_icon_modulate"),
                (DATA_COLOR, "up_hover_icon_modulate"),
                (DATA_COLOR, "up_pressed_icon_modulate"),
                (DATA_COLOR, "up_disabled_icon_modulate"),
                (DATA_COLOR, "down_icon_modulate"),
                (DATA_COLOR, "down_hover_icon_modulate"),
                (DATA_COLOR, "down_pressed_icon_modulate"),
                (DATA_COLOR, "down_disabled_icon_modulate"),
                (DATA_CONSTANT, "buttons_vertical_separation"),
                (DATA_CONSTANT, "field_and_buttons_separation"),
                (DATA_CONSTANT, "buttons_width"),
                (DATA_CONSTANT, "set_min_buttons_width_from_icons"),
            ]
        })
}

/// Spin box `e`'s line edit, spawned when missing: full size less the buttons, passing the
/// mouse, themed as `SpinBoxInnerLineEdit`.
pub fn spin_box_line_edit(registry: &mut Registry, e: Entity) -> Option<Entity> {
    registry.get::<UiSpinBox>(e)?;
    if let Some(l) = field_of(registry, e) {
        return Some(l);
    }
    let l = spawn(registry, "line_edit", Some(e)).ok()?;
    let first = tree::children(registry, e).into_iter().next();
    if first != Some(l) {
        registry.attach(l, e, first).ok()?;
    }
    registry.get_mut::<UiNode>(l)?.flags |= NODE_PART;
    let part = registry.intern(LINE_EDIT_PART).0;
    let variation = registry.intern("SpinBoxInnerLineEdit").0;
    registry.get_mut::<UiStyle>(l)?.variation = variation;
    registry.get_mut::<UiMouse>(l)?.filter = MOUSE_PASS;
    registry.get_mut::<UiPlace>(l)?.anchors = [0.0, 0.0, 1.0, 1.0];
    registry.insert(
        l,
        (UiPart {
            owner: Some(e),
            part,
        },),
    );
    Some(l)
}

fn field_of(registry: &Registry, e: Entity) -> Option<Entity> {
    let part = registry.symbol(LINE_EDIT_PART)?.0;
    tree::children(registry, e).into_iter().find(|&k| {
        registry
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(e) && p.part == part)
    })
}

/// The spin box whose line edit is `field`.
fn owner_of(registry: &Registry, field: Entity) -> Option<Entity> {
    let p = registry.get::<UiPart>(field)?;
    let owner = p
        .owner
        .filter(|&o| registry.get::<UiSpinBox>(o).is_some())?;
    (registry.symbol_name(Symbol(p.part)) == Some(LINE_EDIT_PART)).then_some(owner)
}

fn blob(registry: &Registry, e: Entity, name: &str) -> String {
    let id = registry.blob_id(name);
    let bytes = id.and_then(|id| registry.blob(e, id)).unwrap_or_default();
    String::from_utf8_lossy(bytes).into_owned()
}

// Numbers.

/// Godot's `Math::step_decimals`: the decimals a step needs (0 for whole steps).
fn step_decimals(step: f64) -> i32 {
    const SD: [f64; 10] = [
        0.9999,
        0.09999,
        0.009999,
        0.0009999,
        0.00009999,
        0.000009999,
        0.0000009999,
        0.00000009999,
        0.000000009999,
        0.0000000009999,
    ];
    let abs = step.abs();
    let decs = abs - abs.trunc();
    SD.iter().position(|&d| decs >= d).unwrap_or(0) as i32
}

/// Godot's `Math::range_step_decimals`: 16 for a step of (almost) zero.
pub(crate) fn range_step_decimals(step: f64) -> i32 {
    if step < 0.000_000_000_000_1 {
        16
    } else {
        step_decimals(step)
    }
}

/// Godot's `String::num(v, decimals)`: fixed decimals with trailing zeros dropped (one kept
/// after the point).
pub(crate) fn num(v: f64, decimals: i32) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf" } else { "inf" }.into();
    }
    let d = decimals.clamp(0, 32) as usize;
    let mut s = format!("{v:.d$}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.push('0');
        }
    }
    s
}

/// The text spin box `e` shows for its value now.
fn number(registry: &Registry, e: Entity) -> String {
    let r = registry.get::<UiRange>(e).copied().unwrap_or_default();
    num(r.value, range_step_decimals(r.step))
}

#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn f(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }
}

/// A constant arithmetic expression, as Godot's `Expression` evaluates one: integers stay
/// integers (`7/2` is 3), `%` takes integers only, `**` is a power; `PI`, `TAU`, `INF`, `NAN`.
struct Parser<'a> {
    s: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn skip(&mut self) {
        while self.s.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn eat(&mut self, tok: &str) -> bool {
        self.skip();
        if self.s[self.at..].starts_with(tok.as_bytes()) {
            self.at += tok.len();
            true
        } else {
            false
        }
    }

    fn add(&mut self) -> Option<Num> {
        let mut a = self.mul()?;
        loop {
            if self.eat("+") {
                a = arith(a, self.mul()?, '+')?;
            } else if self.eat("-") {
                a = arith(a, self.mul()?, '-')?;
            } else {
                return Some(a);
            }
        }
    }

    fn mul(&mut self) -> Option<Num> {
        let mut a = self.unary()?;
        loop {
            self.skip();
            let op = match self.s.get(self.at) {
                Some(b'*') if self.s.get(self.at + 1) != Some(&b'*') => '*',
                Some(b'/') => '/',
                Some(b'%') => '%',
                _ => return Some(a),
            };
            self.at += 1;
            a = arith(a, self.unary()?, op)?;
        }
    }

    fn unary(&mut self) -> Option<Num> {
        if self.eat("-") {
            return Some(match self.unary()? {
                Num::Int(i) => Num::Int(i.wrapping_neg()),
                Num::Float(f) => Num::Float(-f),
            });
        }
        if self.eat("+") {
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Option<Num> {
        let mut a = self.atom()?;
        while self.eat("**") {
            a = arith(a, self.unary()?, '^')?;
        }
        Some(a)
    }

    fn atom(&mut self) -> Option<Num> {
        if self.eat("(") {
            let v = self.add()?;
            return self.eat(")").then_some(v);
        }
        self.skip();
        let rest = &self.s[self.at..];
        let word = rest
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_' || **c == b'.')
            .count();
        let w = std::str::from_utf8(&rest[..word]).ok()?;
        // An exponent's sign belongs to the number.
        let mut len = word;
        if w.starts_with(|c: char| c.is_ascii_digit() || c == '.')
            && !w.starts_with("0x")
            && !w.starts_with("0b")
            && w.ends_with(['e', 'E'])
            && matches!(rest.get(word), Some(b'+' | b'-'))
        {
            len += 1 + rest[word + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
        }
        let w = std::str::from_utf8(&rest[..len]).ok()?;
        self.at += len;
        let v = match w {
            "PI" => Num::Float(std::f64::consts::PI),
            "TAU" => Num::Float(std::f64::consts::TAU),
            "INF" => Num::Float(f64::INFINITY),
            "NAN" => Num::Float(f64::NAN),
            _ if w.starts_with("0x") => Num::Int(i64::from_str_radix(&w[2..], 16).ok()?),
            _ if w.starts_with("0b") => Num::Int(i64::from_str_radix(&w[2..], 2).ok()?),
            _ if w.bytes().all(|c| c.is_ascii_digit()) && !w.is_empty() => {
                Num::Int(w.parse().ok()?)
            }
            _ if w.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
                Num::Float(w.parse().ok()?)
            }
            _ => return None,
        };
        Some(v)
    }
}

fn arith(a: Num, b: Num, op: char) -> Option<Num> {
    Some(match (a, b) {
        (Num::Int(x), Num::Int(y)) => Num::Int(match op {
            '+' => x.wrapping_add(y),
            '-' => x.wrapping_sub(y),
            '*' => x.wrapping_mul(y),
            '/' if y == 0 => return None,
            '/' => x.wrapping_div(y),
            '%' if y == 0 => return None,
            '%' => x.wrapping_rem(y),
            _ => (x as f64).powf(y as f64) as i64,
        }),
        _ if op == '%' => return None,
        (a, b) => {
            let (x, y) = (a.f(), b.f());
            Num::Float(match op {
                '+' => x + y,
                '-' => x - y,
                '*' => x * y,
                '/' => x / y,
                _ => x.powf(y),
            })
        }
    })
}

/// The value of constant expression `s`, or `None` when it does not parse or divides an
/// integer by zero.
pub fn evaluate(s: &str) -> Option<f64> {
    let mut p = Parser {
        s: s.as_bytes(),
        at: 0,
    };
    let v = p.add()?;
    p.skip();
    (p.at == s.len()).then(|| v.f())
}

// Text.

/// Godot's `_update_text`: writes the value (with prefix and suffix while not editing) into
/// the line edit, keeping its selection; with `only_if_changed` only when the number, prefix
/// or suffix changed since last shown.
fn update_text(registry: &mut Registry, e: Entity, only_if_changed: bool) {
    let Some(field) = spin_box_line_edit(registry, e) else {
        return;
    };
    let s = *registry.get::<UiSpinBox>(e).unwrap();
    let shown = [
        number(registry, e),
        blob(registry, e, PREFIX_BLOB),
        blob(registry, e, SUFFIX_BLOB),
    ];
    let mut fields = crate::widgets::line_edit::FIELDS
        .take(registry)
        .unwrap_or_default();
    let last = fields.spin.insert(e, shown.clone());
    crate::widgets::line_edit::FIELDS.put(registry, fields);
    if only_if_changed && last.as_ref() == Some(&shown) {
        return;
    }
    let [number, prefix, suffix] = shown;
    let mut text = number;
    let editing = registry.get::<UiTextEdit>(field).is_some_and(|t| t.editing);
    if !editing {
        if !prefix.is_empty() {
            text = format!("{prefix} {text}");
        }
        if !suffix.is_empty() {
            text = format!("{text} {suffix}");
        }
    }
    let current = blob(registry, field, TEXT_BLOB);
    if !s.accepted && s.update_on_text_changed && !current.replace(',', ".").contains('.') {
        let v = registry.get::<UiRange>(e).map_or(0.0, |r| r.value);
        text = num(v, 0);
    }
    line_edit::set_text_with_selection(registry, field, &text);
}

/// Godot's `_text_submitted`: sets the value from `p_string` read as an expression (prefix and
/// suffix left out), then shows the value; text that does not parse is put back.
fn submit(registry: &mut Registry, e: Entity, p_string: &str, cause: u32) {
    if p_string.is_empty() {
        return;
    }
    let Some(&s) = registry.get::<UiSpinBox>(e) else {
        return;
    };
    let field = spin_box_line_edit(registry, e);
    let mut text = p_string.to_string();
    if s.update_on_text_changed {
        text = p_string.replace(',', ".");
        if !text.starts_with('.') && p_string.ends_with('.') {
            return;
        }
        if text.starts_with('.') {
            if let Some(f) = field {
                text::set_text(registry, f, "0.");
                line_edit::set_caret_column(registry, f, 2);
            }
            return;
        }
    }
    let (prefix, suffix) = (
        blob(registry, e, PREFIX_BLOB),
        blob(registry, e, SUFFIX_BLOB),
    );
    let trim = |t: &str| -> String {
        let t = t.strip_prefix(&format!("{prefix} ")).unwrap_or(t);
        t.strip_suffix(&format!(" {suffix}"))
            .unwrap_or(t)
            .to_string()
    };
    let parsed = evaluate(&trim(&text.replace(';', ","))).or_else(|| evaluate(&trim(p_string)));
    if let Some(v) = parsed {
        let _ = set_range(registry, e, v, Some(cause));
    }
    update_text(registry, e, false);
}

/// Commits the line edit's text as Godot's `apply`: the expression in it sets the value.
pub fn apply(registry: &mut Registry, e: Entity) -> Result<(), String> {
    registry
        .get::<UiSpinBox>(e)
        .ok_or_else(|| format!("entity {} is no spin box", e.to_bits()))?;
    let field = spin_box_line_edit(registry, e).ok_or("the spin box has no line edit")?;
    let text = blob(registry, field, TEXT_BLOB);
    submit(registry, e, &text, events::CAUSE_API);
    Ok(())
}

/// Line edit `field` submitted its text: its spin box commits it.
pub(crate) fn submitted(registry: &mut Registry, field: Entity) {
    if let Some(e) = owner_of(registry, field) {
        let text = blob(registry, field, TEXT_BLOB);
        submit(registry, e, &text, events::CAUSE_KEY);
    }
}

/// Line edit `field` entered or left edit mode (`cancel`: by `ui_cancel`): its spin box shows
/// the bare number while editing, and on leaving puts the value back (cancelled or empty) or
/// commits the text.
pub(crate) fn editing_toggled(registry: &mut Registry, field: Entity, on: bool, cancel: bool) {
    let Some(e) = owner_of(registry, field) else {
        return;
    };
    if on {
        let caret = registry.get::<UiTextEdit>(field).map_or(0, |t| t.caret);
        update_text(registry, e, false);
        line_edit::set_caret_column(registry, field, caret);
        let held = registry
            .find_singleton(PLATFORM)
            .and_then(|p| registry.get::<PointerState>(p))
            .is_some_and(|p| p.buttons & 1 != 0);
        let all = registry
            .get::<UiTextEdit>(field)
            .is_some_and(|t| t.select_all_on_focus);
        if all && !held {
            line_edit::select_all(registry, field);
        }
        return;
    }
    if let Some(s) = registry.get_mut::<UiSpinBox>(e) {
        s.accepted = true;
    }
    let text = blob(registry, field, TEXT_BLOB);
    if cancel || text.is_empty() {
        update_text(registry, e, false);
    } else {
        let trimmed = text.strip_suffix('.').unwrap_or(&text);
        let trimmed = trimmed.strip_suffix(',').unwrap_or(trimmed).to_string();
        text::set_text(registry, field, &trimmed);
        update_text(registry, e, true);
        let text = blob(registry, field, TEXT_BLOB);
        submit(registry, e, &text, events::CAUSE_KEY);
    }
}

/// Line edit `field`'s text changed by editing: with `update_on_text_changed` its spin box
/// commits it at once, keeping the caret.
pub(crate) fn text_changed(registry: &mut Registry, field: Entity, text: &str) {
    let Some(e) = owner_of(registry, field) else {
        return;
    };
    let Some(&s) = registry.get::<UiSpinBox>(e) else {
        return;
    };
    if !s.update_on_text_changed {
        return;
    }
    registry.get_mut::<UiSpinBox>(e).unwrap().accepted = false;
    let caret = registry.get::<UiTextEdit>(field).map_or(0, |t| t.caret);
    submit(registry, e, text, events::CAUSE_KEY);
    if !text.replace(',', ".").starts_with('.') {
        line_edit::set_caret_column(registry, field, caret);
    }
}

// Layout.

/// The buttons' geometry (Godot's `_compute_sizes`).
struct Sizes {
    /// The field's right offset: the buttons and the separation before them.
    block: f32,
    buttons_width: f32,
    vsep: f32,
    left: f32,
    up_h: f32,
    down_h: f32,
    second_top: f32,
    sep: f32,
    sep_left: f32,
}

fn sizes(registry: &Registry, e: Entity) -> Sizes {
    let int = |n: &str| value(registry, e, DATA_CONSTANT, n).int();
    let sep = int("field_and_buttons_separation");
    let wanted = int("buttons_width") + sep;
    let widest = ICONS
        .iter()
        .map(|n| {
            let icon = value(registry, e, DATA_ICON, n).entity();
            crate::layout::arrangers::split::texture_size(registry, icon)[0]
        })
        .max()
        .unwrap_or(0);
    let from_icons = int("set_min_buttons_width_from_icons") != 0 || int("buttons_width") < 0;
    let w = if from_icons {
        (widest + sep).max(wanted)
    } else {
        wanted
    };
    let size = registry
        .get::<UiRect>(e)
        .map_or([0; 2], |r| r.size.map(|v| v as i32));
    let rtl = registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0);
    let buttons_width = w - sep;
    let vsep = int("buttons_vertical_separation").clamp(0, size[1].max(0));
    let up_h = (size[1] - vsep) / 2;
    let down_h = size[1] - up_h - vsep;
    Sizes {
        block: w as f32,
        buttons_width: buttons_width as f32,
        vsep: vsep as f32,
        left: if rtl { 0 } else { size[0] - buttons_width } as f32,
        up_h: up_h as f32,
        down_h: down_h as f32,
        second_top: (size[1] - down_h) as f32,
        sep: sep as f32,
        sep_left: if rtl { buttons_width } else { size[0] - w } as f32,
    }
}

impl Sizes {
    fn up(&self) -> [f32; 4] {
        [self.left, 0.0, self.buttons_width, self.up_h]
    }

    fn down(&self) -> [f32; 4] {
        [self.left, self.second_top, self.buttons_width, self.down_h]
    }
}

fn inside(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[1] >= r[1] && p[0] < r[0] + r[2] && p[1] < r[1] + r[3]
}

/// The content minimum: the line edit's minimum plus the buttons beside it.
pub(crate) fn minimum(registry: &Registry, e: Entity, _: f32) -> [f32; 2] {
    let m = field_of(registry, e).map_or([0.0; 2], |f| {
        crate::layout::arrangers::kid(registry, f).bound_min()
    });
    [m[0] + sizes(registry, e).block, m[1]]
}

pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<MeasureFn> {
    registry.get::<UiSpinBox>(e).map(|_| MeasureFn {
        min: minimum,
        height_for_width: false,
    })
}

/// Before layout (and before the line edits' own frame): gives each spin box its line edit,
/// hands it the alignment, editability and select-all-on-focus, keeps it clear of the buttons,
/// drops a hover the pointer left, and shows the value when it changed.
pub(crate) fn sync(registry: &mut Registry) {
    // shortcut: every spin box is visited each frame; follow change logs when they are many.
    for (e, s) in all::<UiSpinBox>(registry) {
        if registry.get::<UiNode>(e).is_none() {
            continue;
        }
        let Some(field) = spin_box_line_edit(registry, e) else {
            continue;
        };
        if let Some(&le) = registry.get::<UiLineEdit>(field) {
            let new = UiLineEdit {
                alignment: s.alignment,
                ..le
            };
            if new != le {
                registry.insert(field, (new,));
            }
        }
        if let Some(&te) = registry.get::<UiTextEdit>(field) {
            let new = UiTextEdit {
                editable: s.editable,
                select_all_on_focus: s.select_all_on_focus,
                ..te
            };
            if new != te {
                registry.insert(field, (new,));
            }
        }
        let block = sizes(registry, e).block;
        if let Some(p) = registry.get::<UiPlace>(field).copied() {
            let offsets = [0.0, 0.0, -block, 0.0];
            if p.offsets != offsets {
                registry.insert(field, (UiPlace { offsets, ..p },));
            }
        }
        let hovered = registry
            .get::<UiState>(e)
            .is_some_and(|st| st.flags & STATE_HOVERED != 0);
        if !hovered && (s.up_hovered || s.down_hovered) {
            let sb = registry.get_mut::<UiSpinBox>(e).unwrap();
            (sb.up_hovered, sb.down_hovered) = (false, false);
        }
        let visible = registry
            .get::<UiGlobal>(e)
            .is_some_and(|g| g.flags & GLOBAL_VISIBLE_IN_TREE != 0);
        if !visible && (s.drag_allowed || s.drag_enabled) {
            let sb = registry.get_mut::<UiSpinBox>(e).unwrap();
            (sb.drag_allowed, sb.drag_enabled) = (false, false);
        }
        update_text(registry, e, true);
    }
}

// Input.

fn now(registry: &Registry) -> f64 {
    registry
        .find_singleton(luna_ecs::CORE)
        .and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.elapsed)
}

/// Godot's `_arrow_clicked`: steps the value up or down by the arrow step, onto the arrow
/// step's grid first with `custom_arrow_round`.
fn arrow(registry: &mut Registry, e: Entity, up: bool, cause: u32) {
    let (Some(&s), Some(&r)) = (registry.get::<UiSpinBox>(e), registry.get::<UiRange>(e)) else {
        return;
    };
    let mut step = if s.custom_arrow_step != 0.0 {
        s.custom_arrow_step
    } else {
        r.step
    };
    let sign = if up { 1.0 } else { -1.0 };
    let v = if s.custom_arrow_round {
        if r.step != 0.0 {
            step = (step / r.step + 0.5).floor() * r.step;
        }
        let on_grid = UiRange { step, ..r };
        let v = on_grid.clamped(r.value);
        if (up && v <= r.value) || (!up && v >= r.value) {
            on_grid.clamped(r.value + sign * step)
        } else {
            v
        }
    } else {
        r.value + sign * step
    };
    let _ = set_range(registry, e, v, Some(cause));
}

fn grab_field(registry: &mut Registry, e: Entity, cause: u32) {
    if let Some(f) = spin_box_line_edit(registry, e) {
        let _ = input::focus_grab(registry, f, true, cause);
    }
}

/// Pointer input on spin box `e` (Godot's `SpinBox::gui_input`): presses on the buttons step
/// or jump to an end, a vertical drag after a press adjusts the value, the wheel steps while
/// the field is being edited. Returns whether it took the record (the wheel).
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let Some(&s) = registry.get::<UiSpinBox>(e) else {
        return false;
    };
    if !s.editable {
        return false;
    }
    let Some(p) = input::local_point(registry, e, at) else {
        return false;
    };
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    };
    let z = sizes(registry, e);
    let (on_up, on_down) = (inside(z.up(), p), inside(z.down(), p));
    let step = registry.get::<UiRange>(e).map_or(1.0, |r| r.step);
    let value = registry.get::<UiRange>(e).map_or(0.0, |r| r.value);
    let pressed = r.flags & INPUT_PRESSED != 0;
    let button = registry
        .symbol_name(Symbol(r.code))
        .unwrap_or("")
        .to_string();
    match r.kind {
        INPUT_MOUSE_BUTTON if pressed && button == "Left" => {
            registry.get_mut::<UiSpinBox>(e).unwrap().accepted = true;
            grab_field(registry, e, cause);
            if on_up || on_down {
                arrow(registry, e, on_up, cause);
            }
            let repeat_at = now(registry) + REPEAT_DELAY;
            let sb = registry.get_mut::<UiSpinBox>(e).unwrap();
            (sb.up_pressed, sb.down_pressed) = (on_up, on_down);
            sb.repeat_at = repeat_at;
            sb.drag_allowed = true;
            (sb.capture, sb.mouse) = (p, p);
            false
        }
        INPUT_MOUSE_BUTTON if pressed && button == "Right" => {
            grab_field(registry, e, cause);
            if on_up || on_down {
                let r = *registry.get::<UiRange>(e).unwrap();
                let v = if on_up { r.max } else { r.min };
                let _ = set_range(registry, e, v, Some(cause));
            }
            false
        }
        INPUT_MOUSE_BUTTON if !pressed && button == "Left" => {
            let sb = registry.get_mut::<UiSpinBox>(e).unwrap();
            (sb.up_pressed, sb.down_pressed) = (false, false);
            sb.repeat_at = 0.0;
            (sb.drag_enabled, sb.drag_allowed) = (false, false);
            if let Some(f) = field_of(registry, e) {
                line_edit::clear_pending_select_all(registry, f);
            }
            false
        }
        INPUT_WHEEL => {
            let editing = field_of(registry, e)
                .and_then(|f| registry.get::<UiTextEdit>(f))
                .is_some_and(|t| t.editing);
            if editing && r.dy != 0.0 {
                let _ = set_range(registry, e, value + step * r.dy as f64, Some(cause));
            }
            editing
        }
        INPUT_POINTER_MOVED => {
            let s = *registry.get::<UiSpinBox>(e).unwrap();
            let left = r.buttons & 1 != 0;
            let mut new = UiSpinBox {
                up_hovered: on_up,
                down_hovered: on_down,
                mouse: p,
                ..s
            };
            if left && s.drag_enabled {
                new.drag_diff += p[1] - s.mouse[1];
                let d = new.drag_diff as f64;
                let diff = -0.01 * d.abs().powf(1.8) * d.signum();
                let r = *registry.get::<UiRange>(e).unwrap();
                let v = (s.drag_base + step * diff).clamp(r.min, r.max.max(r.min));
                registry.insert(e, (new,));
                let _ = set_range(registry, e, v, Some(cause));
                return false;
            }
            let moved = (p[0] - s.capture[0]).hypot(p[1] - s.capture[1]);
            if left && s.drag_allowed && moved > 2.0 {
                new.drag_enabled = true;
                new.drag_base = value;
                new.drag_diff = 0.0;
            }
            if new != s {
                registry.insert(e, (new,));
            }
            false
        }
        _ => false,
    }
}

/// After routing: a held arrow repeats, 0.6 s after the press and then every 0.075 s, while the
/// left button stays down and no drag adjusts the value.
pub(crate) fn tick(registry: &mut Registry) {
    let t = now(registry);
    let left = registry
        .find_singleton(PLATFORM)
        .and_then(|p| registry.get::<PointerState>(p))
        .is_some_and(|p| p.buttons & 1 != 0);
    for (e, s) in all::<UiSpinBox>(registry) {
        if s.repeat_at <= 0.0 || t < s.repeat_at {
            continue;
        }
        if !s.drag_enabled && left {
            let z = sizes(registry, e);
            let (up, down) = (inside(z.up(), s.mouse), inside(z.down(), s.mouse));
            if up || down {
                arrow(registry, e, up, events::CAUSE_POINTER);
            }
            registry.get_mut::<UiSpinBox>(e).unwrap().repeat_at = t + REPEAT_INTERVAL;
        } else {
            registry.get_mut::<UiSpinBox>(e).unwrap().repeat_at = 0.0;
        }
    }
}

// Drawing.

/// Whether node `e` draws as a spin box.
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiSpinBox>(e).is_some()
}

/// What a spin box draws under its line edit (Godot's `NOTIFICATION_DRAW`): the separators,
/// each button's background and its arrow centred in it, in the state's box, icon and colour
/// (disabled at the range's end or while not editable, else pressed, else hovered; neither
/// while a drag adjusts the value).
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    let (Some(&s), Some(&r), Some(_)) = (
        registry.get::<UiSpinBox>(e),
        registry.get::<UiRange>(e),
        registry.get::<UiNode>(e),
    ) else {
        return vec![];
    };
    let z = sizes(registry, e);
    let h = registry.get::<UiRect>(e).map_or(0.0, |r| r.size[1]);
    let mut l = DrawList::new();
    let boxed = |l: &mut DrawList, name: &str, rect: [f32; 4]| {
        if let Some(b) = value(registry, e, DATA_STYLEBOX, name).entity()
            && StyleBox::get(registry, b).is_some()
        {
            l.style_box(b, rect);
        }
    };
    boxed(
        &mut l,
        "up_down_buttons_separator",
        [z.left, z.up_h, z.buttons_width, z.vsep],
    );
    boxed(
        &mut l,
        "field_and_buttons_separator",
        [z.sep_left, 0.0, z.sep, h],
    );
    let state = |dir: &str, disabled: bool, pressed: bool, hovered: bool| {
        let (sb, icon, modulate) = if disabled || !s.editable {
            (
                "_background_disabled",
                "_disabled",
                "_disabled_icon_modulate",
            )
        } else if pressed && !s.drag_enabled {
            ("_background_pressed", "_pressed", "_pressed_icon_modulate")
        } else if hovered && !s.drag_enabled {
            ("_background_hovered", "_hover", "_hover_icon_modulate")
        } else {
            ("_background", "", "_icon_modulate")
        };
        (
            format!("{dir}{sb}"),
            format!("{dir}{icon}"),
            format!("{dir}{modulate}"),
        )
    };
    let up = state(
        "up",
        r.value == r.max && !r.allow_greater,
        s.up_pressed,
        s.up_hovered,
    );
    let down = state(
        "down",
        r.value == r.min && !r.allow_lesser,
        s.down_pressed,
        s.down_hovered,
    );
    boxed(&mut l, &up.0, z.up());
    boxed(&mut l, &down.0, z.down());
    for ((_, icon, modulate), rect) in [(up, z.up()), (down, z.down())] {
        let Some(t) = value(registry, e, DATA_ICON, &icon).entity() else {
            continue;
        };
        let size = crate::layout::arrangers::split::texture_size(registry, Some(t));
        let x = rect[0] + ((rect[2] as i32 - size[0]) / 2) as f32;
        let y = rect[1] + ((rect[3] as i32 - size[1]) / 2) as f32;
        let c = value(registry, e, DATA_COLOR, &modulate).color();
        l.texture(t, [x, y], c);
    }
    l.to_bytes()
}
