mod expression;

pub use expression::evaluate;

use luna_ecs::{Entity, EntityMap, Registry, component};
use luna_platform_module::{
    INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, INPUT_WHEEL, PLATFORM, PointerState,
};
use luna_ui::text;
use luna_ui::widgets::button::{self, UiPressable};
use luna_ui::widgets::line_edit::{self, UiLineEdit, UiTextEdit};
use luna_ui::widgets::range::{self, UiRange};
use luna_ui::{SIZE_EXPAND, SIZE_FILL, UiBox, UiEvent, UiFocus, UiInputLog, UiMouse};

use crate::{define, input_record, instances, now, part, spawn_part};

pub const SPIN_BOX: &str = "luna.ui_kit.spin_box";
pub const SPIN_VALUE_CHANGED: &str = "luna.ui_kit.spin_box.value_changed";
pub const PREFIX_BLOB: &str = "luna-ui-kit::prefix";
pub const SUFFIX_BLOB: &str = "luna-ui-kit::suffix";

component! {
    /// A numeric field and two step buttons. Its value, limits and regular step live in `UiRange`.
    pub struct UiSpinBox {
        pub custom_arrow_step: f64,
        pub editable: bool,
        pub custom_arrow_round: bool,
        pub select_all_on_focus: bool,
        pub update_on_text_changed: bool,
        pub alignment: u8,
    }
}

impl Default for UiSpinBox {
    fn default() -> Self {
        Self {
            custom_arrow_step: 0.0,
            editable: true,
            custom_arrow_round: false,
            select_all_on_focus: false,
            update_on_text_changed: false,
            alignment: text::ALIGN_LEFT,
        }
    }
}

#[derive(Default)]
pub(crate) struct SpinInputs {
    shown: EntityMap<(u64, u64, bool)>,
    holds: EntityMap<Hold>,
}

struct Hold {
    arrow: Entity,
    up: bool,
    repeat_at: f64,
    at: f64,
    drag: Option<(f64, f64)>,
    cause: u32,
}

pub(crate) fn register(registry: &mut Registry) {
    for blob in [PREFIX_BLOB, SUFFIX_BLOB] {
        registry.register_blob(blob);
    }
    if let Some(definition) = define(registry, SPIN_BOX, "HBoxContainer") {
        registry.insert(
            definition,
            (UiSpinBox::default(), UiRange::default(), UiBox::default()),
        );
    }
}

pub fn spawn_spin_box(registry: &mut Registry, parent: Option<Entity>) -> Result<Entity, String> {
    let spin = luna_ui::spawn(registry, SPIN_BOX, parent)?;
    let field = spawn_part(registry, spin, spin, "line_edit", "line_edit")?;
    luna_ui::set_size_flags(registry, field, 0, SIZE_FILL | SIZE_EXPAND)?;
    registry.get_mut::<UiMouse>(field).unwrap().filter = luna_ui::MOUSE_PASS;
    registry.insert(field, (UiInputLog {},));
    let arrows = spawn_part(registry, spin, spin, "arrows", "vbox")?;
    registry.get_mut::<UiBox>(arrows).unwrap().separation = 0;
    for (name, label, description) in [
        ("up", "+", "ui_kit.spin_box.increase"),
        ("down", "−", "ui_kit.spin_box.decrease"),
    ] {
        let arrow = spawn_part(registry, spin, arrows, name, "button")?;
        text::set_text(registry, arrow, label);
        luna_ui::a11y::set_name(registry, arrow, luna_i18n::msg(description));
        // A screen reader can still focus or activate a step button.
        registry.get_mut::<UiFocus>(arrow).unwrap().mode = luna_ui::FOCUS_ACCESSIBILITY;
        registry.insert(arrow, (UiInputLog {},));
        luna_ui::set_size_flags(registry, arrow, 1, SIZE_EXPAND | SIZE_FILL)?;
    }
    show(registry, spin, field, false);
    Ok(spin)
}

fn blob(registry: &mut Registry, node: Entity, name: &str) -> String {
    let id = registry.register_blob(name);
    String::from_utf8_lossy(registry.blob(node, id).unwrap_or_default()).into_owned()
}

fn number(range: UiRange) -> String {
    let fraction = range.step.fract().abs();
    let places = (0..=9).find(|places| fraction >= 0.9999 * 0.1_f64.powi(*places));
    let places = if range.step.abs() < 1e-13 {
        16
    } else {
        places.unwrap_or(0) as usize
    };
    let mut text = format!("{:.*}", places, range.value);
    if let Some(point) = text.find('.') {
        text.truncate(text.trim_end_matches('0').len().max(point + 2));
    }
    text
}

fn show(registry: &mut Registry, spin: Entity, field: Entity, editing: bool) {
    let range = registry.get::<UiRange>(spin).copied().unwrap_or_default();
    let number = number(range);
    let shown = if editing {
        number
    } else {
        let prefix = blob(registry, spin, PREFIX_BLOB);
        let suffix = blob(registry, spin, SUFFIX_BLOB);
        [prefix, number, suffix]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    if text::shown(registry, field) != shown {
        line_edit::set_text_with_selection(registry, field, &shown);
    }
}

fn set_value(registry: &mut Registry, spin: Entity, value: f64, cause: u32) {
    let Some(before) = registry.get::<UiRange>(spin).map(|range| range.value) else {
        return;
    };
    if !value.is_finite() || range::set_value(registry, spin, value).is_err() {
        return;
    }
    let value = registry.get::<UiRange>(spin).unwrap().value;
    if value != before {
        let mut event = luna_ui::events::event(registry, SPIN_VALUE_CHANGED, cause, spin);
        event.f[0] = value;
        luna_ui::events::emit(registry, event, &[]);
    }
}

fn commit(registry: &mut Registry, spin: Entity, text: &str, cause: u32) {
    let prefix = blob(registry, spin, PREFIX_BLOB);
    let suffix = blob(registry, spin, SUFFIX_BLOB);
    let text = text.trim();
    let text = text.strip_prefix(&prefix).unwrap_or(text).trim_start();
    let text = text.strip_suffix(&suffix).unwrap_or(text).trim_end();
    if let Some(value) = evaluate(&text.replace(',', ".")) {
        set_value(registry, spin, value, cause);
    }
}

/// Commits the number or arithmetic expression currently shown by the field.
pub fn apply_spin_box(registry: &mut Registry, spin: Entity) -> Result<(), String> {
    let field = part(registry, spin, "line_edit").ok_or("the spin box has no line edit")?;
    let value = text::text(registry, field);
    commit(registry, spin, &value, luna_ui::events::CAUSE_API);
    let editing = registry
        .get::<UiTextEdit>(field)
        .is_some_and(|edit| edit.editing);
    show(registry, spin, field, editing);
    Ok(())
}

fn step(registry: &mut Registry, spin: Entity, up: bool, cause: u32) {
    let Some((&model, &state)) = registry
        .get::<UiRange>(spin)
        .zip(registry.get::<UiSpinBox>(spin))
    else {
        return;
    };
    let amount = if state.custom_arrow_step != 0.0 {
        state.custom_arrow_step
    } else {
        model.step
    };
    let dir = if up { 1.0 } else { -1.0 };
    let value = if state.custom_arrow_round && amount > 0.0 {
        let units = model.value / amount;
        (if up {
            units.floor() + 1.0
        } else {
            units.ceil() - 1.0
        }) * amount
    } else {
        model.value + dir * amount
    };
    set_value(registry, spin, value, cause);
}

impl SpinInputs {
    pub(crate) fn input(
        &mut self,
        registry: &mut Registry,
        source: Entity,
        spin: Entity,
        name: u32,
        event: UiEvent,
        payload: &[u8],
    ) {
        let Some(state) = registry.get::<UiSpinBox>(spin).copied() else {
            return;
        };
        let field = name == registry.intern("line_edit").0;
        if field {
            self.field(registry, source, spin, state, event, payload);
        } else if name == registry.intern("up").0 || name == registry.intern("down").0 {
            let up = name == registry.intern("up").0;
            if state.editable {
                self.arrow(registry, source, spin, event, payload, up);
            }
        }
    }

    fn field(
        &mut self,
        registry: &mut Registry,
        field: Entity,
        spin: Entity,
        state: UiSpinBox,
        event: UiEvent,
        payload: &[u8],
    ) {
        let submitted = event.kind == registry.intern("text_submitted").0;
        let changed = event.kind == registry.intern("text_changed").0;
        let editing = registry
            .get::<UiTextEdit>(field)
            .is_some_and(|edit| edit.editing);
        if submitted || (changed && state.update_on_text_changed) {
            if let Ok(text) = std::str::from_utf8(payload) {
                commit(registry, spin, text, event.cause);
            }
            if submitted {
                show(registry, spin, field, editing);
            } else if let Some(range) = registry.get::<UiRange>(spin) {
                self.shown
                    .insert(spin, (range.value.to_bits(), range.step.to_bits(), editing));
            }
        } else if event.kind == registry.intern("editing_toggled").0 {
            if event.i == [0, 0] {
                let text = text::text(registry, field);
                commit(
                    registry,
                    spin,
                    text.trim_end_matches(['.', ',']),
                    event.cause,
                );
            }
            show(registry, spin, field, event.i[0] != 0);
        } else if state.editable
            && editing
            && let Some(input) =
                input_record(registry, event, payload).filter(|input| input.kind == INPUT_WHEEL)
            && let Some(range) = registry.get::<UiRange>(spin)
        {
            set_value(
                registry,
                spin,
                range.value + range.step * f64::from(input.dy),
                event.cause,
            );
        }
    }

    fn arrow(
        &mut self,
        registry: &mut Registry,
        arrow: Entity,
        spin: Entity,
        event: UiEvent,
        payload: &[u8],
        up: bool,
    ) {
        let button_pressed = event.kind == registry.intern("pressed").0;
        if button_pressed
            && event.cause != luna_ui::events::CAUSE_POINTER
            && event.cause != luna_ui::events::CAUSE_AGENT
        {
            step(registry, spin, up, event.cause);
            return;
        }
        let Some(input) = input_record(registry, event, payload) else {
            return;
        };
        let Some(range) = registry.get::<UiRange>(spin).copied() else {
            return;
        };
        match input.kind {
            INPUT_MOUSE_BUTTON => {
                let code = registry
                    .symbol_name(luna_ecs::Symbol(input.code))
                    .unwrap_or_default();
                match (code, input.flags & INPUT_PRESSED != 0) {
                    ("Left", true) => {
                        step(registry, spin, up, event.cause);
                        self.holds.insert(
                            spin,
                            Hold {
                                arrow,
                                up,
                                at: event.f[1],
                                repeat_at: now(registry) + 0.6,
                                drag: None,
                                cause: event.cause,
                            },
                        );
                    }
                    ("Left", false) => {
                        self.holds.remove(&spin);
                    }
                    ("Right", true) => {
                        set_value(
                            registry,
                            spin,
                            if up { range.max } else { range.min },
                            event.cause,
                        );
                    }
                    _ => {}
                }
            }
            INPUT_POINTER_MOVED => {
                if let Some(hold) = self.holds.get_mut(&spin) {
                    let at = event.f[1];
                    if let Some((start, base)) = hold.drag {
                        let delta = start - at;
                        let value =
                            base + range.step * delta.signum() * delta.abs().powf(1.8) * 0.01;
                        set_value(registry, spin, value, event.cause);
                    } else if (at - hold.at).abs() > 2.0 {
                        hold.drag = Some((at, range.value));
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn sync(&mut self, registry: &mut Registry) {
        let mouse_held = registry
            .find_singleton(PLATFORM)
            .and_then(|platform| registry.get::<PointerState>(platform))
            .is_some_and(|pointer| pointer.buttons & 1 != 0);
        let now = now(registry);
        self.holds.retain(|&node, hold| {
            mouse_held
                && registry.contains(hold.arrow)
                && registry
                    .get::<UiSpinBox>(node)
                    .is_some_and(|spin| spin.editable)
        });
        for (&spin, hold) in &mut self.holds {
            if hold.drag.is_none() && now >= hold.repeat_at {
                step(registry, spin, hold.up, hold.cause);
                hold.repeat_at = now + 0.075;
            }
        }
        self.shown.retain(|&node, _| registry.contains(node));
        for (spin, state) in instances::<UiSpinBox>(registry) {
            let Some(field) = part(registry, spin, "line_edit") else {
                continue;
            };
            let Some(edit) = registry.get::<UiTextEdit>(field).copied() else {
                continue;
            };
            if edit.editable != state.editable
                || edit.select_all_on_focus != state.select_all_on_focus
            {
                let edit = registry.get_mut::<UiTextEdit>(field).unwrap();
                edit.editable = state.editable;
                edit.select_all_on_focus = state.select_all_on_focus;
            }
            if registry
                .get::<UiLineEdit>(field)
                .is_some_and(|edit| edit.alignment != state.alignment)
            {
                registry.get_mut::<UiLineEdit>(field).unwrap().alignment = state.alignment;
            }
            for arrow in ["up", "down"]
                .into_iter()
                .filter_map(|name| part(registry, spin, name))
                .collect::<Vec<_>>()
            {
                if registry
                    .get::<UiPressable>(arrow)
                    .is_some_and(|b| b.disabled == state.editable)
                {
                    button::set_disabled(registry, arrow, !state.editable);
                }
            }
            let range = registry.get::<UiRange>(spin).copied().unwrap_or_default();
            let shown = (range.value.to_bits(), range.step.to_bits(), edit.editing);
            let changed = self.shown.insert(spin, shown) != Some(shown);
            if changed || !edit.editing {
                show(registry, spin, field, edit.editing);
            }
        }
    }
}
