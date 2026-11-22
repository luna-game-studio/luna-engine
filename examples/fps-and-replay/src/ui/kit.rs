use luna::luna_ecs::EventCursor;
use luna::luna_i18n::msg;
use luna::luna_platform_module::{
    INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, InputEvent,
};
use luna::luna_ui::{
    self, UiA11y, UiFocus, UiInputLog, UiPlace, UiRect, UiState, a11y, draw, events, text,
};
use luna::luna_ui_kit as kit;
use luna::{Entity, Registry, component};

use super::{DemoUi, add, add_text, fill, min_size, section};

const LEVEL: &str = "demo.ui.level";
const LEVEL_CHANGED: &str = "demo.ui.level.changed";

component! {
    /// The demo's custom level control, in percent.
    pub struct DemoLevel { pub value: u8 }
    name: "luna-demo::DemoLevel"
}

component! {
    /// An action that opens a dialog from the widget showcase.
    pub struct DemoOpenDialog { pub dialog: Option<Entity> }
    name: "luna-demo::DemoOpenDialog"
}

pub(super) fn register(registry: &mut Registry) {
    registry.register::<DemoOpenDialog>();
    if let Some(definition) = luna_ui::define_kind(registry, LEVEL, "Control") {
        let role = registry.intern("slider").0;
        registry.insert(
            definition,
            (
                DemoLevel { value: 25 },
                UiPlace {
                    min_size: [100.0, 24.0],
                    ..UiPlace::default()
                },
                UiFocus {
                    mode: luna_ui::FOCUS_ALL,
                    ..UiFocus::default()
                },
                UiInputLog {},
                UiA11y {
                    role,
                    actions: a11y::ACTION_FOCUS
                        | a11y::ACTION_INCREMENT
                        | a11y::ACTION_DECREMENT
                        | a11y::ACTION_SET_VALUE,
                    ..UiA11y::default()
                },
            ),
        );
    }
}

pub(super) fn showcase(
    registry: &mut Registry,
    ui: &mut DemoUi,
    flow: Entity,
) -> Result<(), String> {
    let section = section(registry, flow, msg("demo.kit.title"))?;
    ui.compositions = Some(section);

    let row = add(registry, "hbox", section)?;
    add_text(registry, "label", row, msg("demo.kit.quantity"))?;
    let spin = kit::spawn_spin_box(registry, Some(row))?;
    fill(registry, spin, 0)?;
    let range = registry
        .get_mut::<luna_ui::widgets::range::UiRange>(spin)
        .unwrap();
    range.value = 5.0;

    let row = add(registry, "hbox", section)?;
    let option = kit::spawn_option_button(registry, Some(row))?;
    fill(registry, option, 0)?;
    let menu = kit::spawn_menu_button(registry, Some(row), msg("demo.kit.actions"))?;
    fill(registry, menu, 0)?;
    let popup = kit::button_popup(registry, menu)?;
    for (index, key) in [
        "demo.controls.low",
        "demo.controls.mid",
        "demo.controls.high",
    ]
    .into_iter()
    .enumerate()
    {
        kit::option_add_item(registry, option, msg(key), index as i64)?;
        luna_ui::widgets::menu::add_item(registry, popup, msg(key), index as i64)?;
    }

    let tabs = kit::spawn_tab_container(registry, Some(section))?;
    min_size(registry, tabs, [0.0, 100.0]);
    for (title, body) in [
        ("demo.kit.primary", "demo.kit.primary_page"),
        ("demo.kit.secondary", "demo.kit.secondary_page"),
    ] {
        let page = luna_ui::spawn(registry, "label", None)?;
        text::set_text(registry, page, msg(body));
        kit::add_tab_page(registry, tabs, page, msg(title))?;
    }

    let row = add(registry, "hbox", section)?;
    for (label, prompt, confirm) in [
        ("demo.kit.message", "demo.kit.message_body", false),
        ("demo.kit.confirm", "demo.kit.confirm_body", true),
    ] {
        let button = add_text(registry, "button", row, msg(label))?;
        fill(registry, button, 0)?;
        let dialog = if confirm {
            kit::spawn_confirmation_dialog(registry, Some(button), msg(prompt))?
        } else {
            kit::spawn_accept_dialog(registry, Some(button), msg(prompt))?
        };
        for (part, key) in [("ok", "demo.kit.ok"), ("cancel", "demo.kit.cancel")] {
            if let Some(button) = kit::part(registry, dialog, part) {
                text::set_text(registry, button, msg(key));
            }
        }
        registry.insert(
            button,
            (DemoOpenDialog {
                dialog: Some(dialog),
            },),
        );
    }

    let foldable = kit::spawn_foldable(registry, Some(section), msg("demo.kit.advanced"))?;
    let content =
        kit::part(registry, foldable, "content").ok_or("the foldable has no content box")?;
    let split = kit::spawn_split(registry, Some(content), false)?;
    min_size(registry, split, [0.0, 44.0]);
    for (name, color) in [
        ("demo.kit.primary", [0.20, 0.29, 0.44, 1.0]),
        ("demo.kit.secondary", [0.28, 0.35, 0.38, 1.0]),
    ] {
        let pane = add(registry, "color_rect", split)?;
        registry
            .get_mut::<luna_ui::UiColorRect>(pane)
            .unwrap()
            .color = color;
        fill(registry, pane, 0)?;
        let label = add_text(registry, "label", pane, msg(name))?;
        let place = registry.get_mut::<UiPlace>(label).unwrap();
        place.anchors = [0.0, 0.0, 1.0, 1.0];
        let label = registry.get_mut::<text::UiLabel>(label).unwrap();
        label.h_align = text::ALIGN_H_CENTER;
        label.v_align = text::VALIGN_CENTER;
    }

    add_text(registry, "label", section, msg("demo.kit.level"))?;
    let level = luna_ui::spawn(registry, LEVEL, Some(section))?;
    a11y::set_name(registry, level, msg("demo.kit.level"));
    let consumes = registry.register_blob(luna_ui::CONSUMES);
    registry.set_blob(level, consumes, b"ui_left\nui_right".to_vec());
    ui.level = Some(level);
    Ok(())
}

pub(super) struct Showcase {
    cursor: EventCursor,
}

impl Showcase {
    pub(super) fn new(registry: &mut Registry) -> Self {
        Self {
            cursor: events::cursor(registry),
        }
    }

    pub(super) fn update(&mut self, registry: &mut Registry, singleton: Entity) {
        let level = registry.get::<DemoUi>(singleton).and_then(|ui| ui.level);
        let pressed = registry.intern("pressed").0;
        for (event, payload) in events::read(registry, &mut self.cursor).unwrap_or_default() {
            let Some(source) = event.source else { continue };
            if event.kind == pressed
                && let Some(dialog) = registry
                    .get::<DemoOpenDialog>(source)
                    .and_then(|button| button.dialog)
            {
                let _ = kit::show_dialog(registry, dialog, [260.0, 88.0]);
            } else if Some(source) == level {
                level_input(registry, source, event, &payload);
            }
        }
    }
}

pub(super) fn draw_level(
    registry: &mut Registry,
    singleton: Entity,
    drawn: &mut Option<(Entity, [f32; 2], u8, bool)>,
) {
    let Some(level) = registry.get::<DemoUi>(singleton).and_then(|ui| ui.level) else {
        return;
    };
    let Some(DemoLevel { value }) = registry.get::<DemoLevel>(level).copied() else {
        return;
    };
    let value = value.min(100);
    let size = registry
        .get::<UiRect>(level)
        .map_or([0.0; 2], |rect| rect.size);
    let focused = registry
        .get::<UiState>(level)
        .is_some_and(|state| state.flags & luna_ui::STATE_FOCUS_VISIBLE != 0);
    let current = (level, size, value, focused);
    if *drawn == Some(current) {
        return;
    }
    *drawn = Some(current);
    let [width, height] = size;
    let fill = width * f32::from(value) / 100.0;
    let mut list = draw::DrawList::new();
    list.rect(
        [0.0, 0.0, width, height],
        [0.17, 0.20, 0.27, 1.0],
        true,
        -1.0,
        false,
    );
    list.rect(
        [0.0, 0.0, fill, height],
        [0.30, 0.66, 0.81, 1.0],
        true,
        -1.0,
        false,
    );
    if focused {
        list.rect(
            [0.0, 0.0, width, height],
            [0.89, 0.93, 1.0, 1.0],
            false,
            2.0,
            false,
        );
    }
    draw::set_draw(registry, level, &list);
    let described = registry.register_blob(a11y::A11Y_VALUE);
    registry.set_blob(level, described, format!("{value}%").into_bytes());
}

fn level_input(registry: &mut Registry, level: Entity, event: luna_ui::UiEvent, payload: &[u8]) {
    let Some(old) = registry.get::<DemoLevel>(level).copied() else {
        return;
    };
    let mut value = f64::from(old.value);
    if event.kind == registry.intern("input").0
        && payload.len() == std::mem::size_of::<InputEvent>()
    {
        let input = InputEvent::from_bytes(payload);
        let pressed = input.flags & INPUT_PRESSED != 0;
        let left = registry.symbol_name(luna::luna_ecs::Symbol(input.code)) == Some("Left");
        if (input.kind == INPUT_MOUSE_BUTTON && pressed && left)
            || (input.kind == INPUT_POINTER_MOVED && input.buttons & 1 != 0)
        {
            let width = registry
                .get::<UiRect>(level)
                .map_or(0.0, |rect| rect.size[0]);
            if width > 0.0 {
                value = (event.f[0] * 100.0 / f64::from(width)).round();
            }
        } else if pressed && luna_ui::input_matches(registry, &input, "ui_right", true) {
            value += 10.0;
        } else if pressed && luna_ui::input_matches(registry, &input, "ui_left", true) {
            value -= 10.0;
        }
    } else if event.kind == registry.intern("action").0 {
        let action = registry.symbol_name(luna::luna_ecs::Symbol(event.i[0] as u32));
        match action {
            Some("increment") => value += 10.0,
            Some("decrement") => value -= 10.0,
            Some("set_value") => {
                if let Ok(text) = std::str::from_utf8(payload)
                    && let Ok(requested) = text.trim_end_matches('%').parse::<f64>()
                    && requested.is_finite()
                {
                    value = requested;
                }
            }
            _ => {}
        }
    }
    let value = value.clamp(0.0, 100.0) as u8;
    if old.value != value {
        registry.get_mut::<DemoLevel>(level).unwrap().value = value;
        let mut changed = events::event(registry, LEVEL_CHANGED, event.cause, level);
        changed.i[0] = i64::from(value);
        events::emit(registry, changed, &[]);
    }
}
