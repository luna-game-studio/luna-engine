//! Roles, and what each widget tells a screen reader: its role, name, value, state and actions
//! (Godot's per-control accessibility updates). A widget adds itself with one line in
//! [`WIDGETS`].

use luna_ecs::{Entity, Registry, Symbol};
use luna_platform::accesskit::{
    Action, HasPopup, Node, Orientation, Role, TextPosition, TextSelection, Toggled,
};

use super::node_id;
use crate::text::{TEXT_BLOB, UiLabel};
use crate::widgets::button::{CHECK_SWITCH, URI_BLOB, UiCheck, UiLink, UiPressable};
use crate::widgets::menu::{CHECKABLE_NONE, CHECKABLE_RADIO, UiMenu, UiMenuItem};
use crate::widgets::range::{UiProgress, UiRange, UiScrollBar, UiSlider, UiTextureProgress};
use crate::widgets::visuals::{UiColorRect, UiNinePatch, UiPanel, UiTextureRect};
use crate::widgets::{line_edit, rich_text, subviewport, text_edit, video};
use crate::*;

/// Role names (the symbols `UiA11y::role` holds; Godot's `AccessibilityRole` in snake case) and
/// the AccessKit roles they stand for.
pub const ROLES: &[(&str, Role)] = &[
    ("unknown", Role::Unknown),
    ("container", Role::GenericContainer),
    ("static_text", Role::Label),
    ("panel", Role::Pane),
    ("button", Role::Button),
    ("default_button", Role::DefaultButton),
    ("link", Role::Link),
    ("check_box", Role::CheckBox),
    ("radio_button", Role::RadioButton),
    ("check_button", Role::Switch),
    ("scroll_bar", Role::ScrollBar),
    ("scroll_view", Role::ScrollView),
    ("splitter", Role::Splitter),
    ("slider", Role::Slider),
    ("spin_button", Role::SpinButton),
    ("progress_indicator", Role::ProgressIndicator),
    ("text_field", Role::TextInput),
    ("multiline_text_field", Role::MultilineTextInput),
    ("color_picker", Role::ColorWell),
    ("table", Role::Table),
    ("cell", Role::Cell),
    ("row", Role::Row),
    ("row_group", Role::RowGroup),
    ("row_header", Role::RowHeader),
    ("column_header", Role::ColumnHeader),
    ("tree", Role::Tree),
    ("tree_item", Role::TreeItem),
    ("list", Role::List),
    ("list_item", Role::ListItem),
    ("list_box", Role::ListBox),
    ("list_box_option", Role::ListBoxOption),
    ("tab_bar", Role::TabList),
    ("tab", Role::Tab),
    ("tab_panel", Role::TabPanel),
    ("menu_bar", Role::MenuBar),
    ("menu", Role::Menu),
    ("menu_item", Role::MenuItem),
    ("menu_item_check_box", Role::MenuItemCheckBox),
    ("menu_item_radio", Role::MenuItemRadio),
    ("image", Role::Image),
    ("window", Role::Window),
    ("title_bar", Role::TitleBar),
    ("dialog", Role::Dialog),
    ("tooltip", Role::Tooltip),
    ("region", Role::Region),
    ("text_run", Role::TextRun),
    ("audio", Role::Audio),
    ("video", Role::Video),
];

/// The name of AccessKit role `role` (`container` for roles without one).
pub fn role_name(role: Role) -> &'static str {
    ROLES
        .iter()
        .find(|r| r.1 == role)
        .map_or("container", |r| r.0)
}

/// The AccessKit role named `name`.
pub(crate) fn role_named(name: &str) -> Option<Role> {
    ROLES.iter().find(|r| r.0 == name).map(|r| r.1)
}

/// Fills in node `e`'s description when `e` is the widget; returns whether it was.
type Describe = fn(&Registry, Entity, &mut Node) -> bool;

/// Each widget's description, tried in order (the first that takes a node wins), with the
/// components it reads, which a reader's tree watches for changes. One line per widget.
pub(crate) const WIDGETS: &[(&[&str], Describe)] = &[
    (&[UiPart::NAME, line_edit::UiTextEdit::NAME], text_run),
    (
        &[text_edit::UiTextArea::NAME, line_edit::UiTextEdit::NAME],
        text_area,
    ),
    (&[line_edit::UiTextEdit::NAME], text_field),
    (&[UiRange::NAME, UiSlider::NAME, UiScrollBar::NAME], range),
    (&[UiPressable::NAME, UiCheck::NAME, UiLink::NAME], button),
    (&[UiMenuItem::NAME], menu_item),
    (&[UiMenu::NAME], |w, e, n| {
        has::<UiMenu>(w, e) && set_role(n, Role::Menu)
    }),
    (&[UiScroll::NAME], scroll),
    (&[UiWindow::NAME], |w, e, n| window(w, e, n, Role::Window)),
    (&[UiLabel::NAME], label),
    (
        &[
            rich_text::UiRichText::NAME,
            rich_text::UiRichTextState::NAME,
        ],
        rich_text::describe,
    ),
    (&[UiPanel::NAME], |w, e, n| {
        has::<UiPanel>(w, e) && set_role(n, Role::Pane)
    }),
    (&[UiColorRect::NAME], color_rect),
    (&[UiTextureRect::NAME, UiNinePatch::NAME], |w, e, n| {
        (has::<UiTextureRect>(w, e) || has::<UiNinePatch>(w, e)) && set_role(n, Role::Image)
    }),
    (&[video::UiVideo::NAME], player),
    (&[subviewport::UiSubViewportHost::NAME], host),
];

/// Blobs the descriptions read.
pub(crate) const BLOBS: &[&str] = &[
    TEXT_BLOB,
    URI_BLOB,
    line_edit::PLACEHOLDER_BLOB,
    text_edit::CARETS_BLOB,
];

/// Whether the node is shown and belongs in the reader's tree.
pub(crate) fn listed(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiCanvas>(e).is_none_or(|c| c.visible)
        && registry.get::<UiMenuItem>(e).is_none_or(|i| !i.separator)
}

/// The highlighted popup item takes the reader's focus.
pub(crate) fn focused_item(registry: &Registry, e: Entity) -> Option<Entity> {
    if registry.get::<UiMenu>(e).is_some() {
        let items = widgets::menu::menu_items(registry, e);
        return items
            .get(widgets::menu::focused_item(registry, e)?)
            .copied();
    }
    None
}

fn has<T: luna_ecs::Component>(registry: &Registry, e: Entity) -> bool {
    registry.get::<T>(e).is_some()
}

fn set_role(n: &mut Node, role: Role) -> bool {
    n.set_role(role);
    true
}

pub(crate) fn blob_text(registry: &Registry, e: Entity, name: &str) -> String {
    let id = registry.blob_id(name);
    let bytes = id.and_then(|id| registry.blob(e, id)).unwrap_or_default();
    String::from_utf8_lossy(bytes).into_owned()
}

fn text_of(registry: &Registry, e: Entity) -> String {
    crate::text::shown(registry, e)
}

/// A node without children of its own: what it shows is its description.
fn leaf(n: &mut Node) {
    n.clear_children();
}

fn label_from_text(registry: &Registry, e: Entity, n: &mut Node) {
    let text = text_of(registry, e);
    if !text.is_empty() {
        n.set_label(text);
    }
}

fn actions(n: &mut Node, list: &[Action]) {
    for &a in list {
        n.add_action(a);
    }
}

/// Item `e`'s place among its parent's children that `keep`, 1 based, and their count.
fn place_in_set(registry: &Registry, e: Entity, n: &mut Node, keep: impl Fn(Entity) -> bool) {
    let Some(p) = tree::parent(registry, e) else {
        return;
    };
    let items: Vec<Entity> = tree::children(registry, p)
        .into_iter()
        .filter(|&c| keep(c))
        .collect();
    if let Some(i) = items.iter().position(|&c| c == e) {
        n.set_position_in_set(i + 1);
        n.set_size_of_set(items.len());
    }
}

/// The text a field shows a reader: its own, or secret characters.
fn field_text(registry: &Registry, e: Entity, te: &line_edit::UiTextEdit) -> String {
    let text = text_of(registry, e);
    if !te.secret {
        return text;
    }
    let c = char::from_u32(te.secret_char)
        .filter(|&c| c != '\0')
        .unwrap_or('•');
    text.chars().map(|_| c).collect()
}

/// The label part showing a line edit's text: the field's one text run.
fn text_run(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(part) = registry.get::<UiPart>(e) else {
        return false;
    };
    let Some(te) = part
        .owner
        .and_then(|o| registry.get::<line_edit::UiTextEdit>(o))
    else {
        return false;
    };
    if registry.symbol_name(Symbol(part.part)) != Some(line_edit::TEXT_PART) {
        return false;
    }
    let text = field_text(registry, part.owner.unwrap(), te);
    n.set_role(Role::TextRun);
    n.set_character_lengths(text.chars().map(|c| c.len_utf8() as u8).collect::<Vec<_>>());
    let mut starts = Vec::new();
    let mut after_space = true;
    for (i, c) in text.chars().enumerate() {
        if !c.is_whitespace() && after_space {
            starts.push(i.min(255) as u8);
        }
        after_space = c.is_whitespace();
    }
    n.set_word_starts(starts);
    n.set_value(text);
    leaf(n);
    true
}

/// The text label part of line edit `e`.
fn run_of(registry: &Registry, e: Entity) -> Option<Entity> {
    let want = registry.symbol(line_edit::TEXT_PART)?.0;
    registry.descendants(e).find(|&d| {
        registry
            .get::<UiPart>(d)
            .is_some_and(|p| p.owner == Some(e) && p.part == want)
    })
}

fn text_field(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(te) = registry.get::<line_edit::UiTextEdit>(e) else {
        return false;
    };
    n.set_role(Role::TextInput);
    n.set_value(field_text(registry, e, te));
    let placeholder = line_edit::placeholder(registry, e);
    if !placeholder.is_empty() {
        n.set_placeholder(placeholder);
    }
    if !te.editable {
        n.set_read_only();
    }
    actions(
        n,
        &[
            Action::SetTextSelection,
            Action::ReplaceSelectedText,
            Action::SetValue,
        ],
    );
    if te.context_menu {
        n.add_action(Action::ShowContextMenu);
    }
    leaf(n);
    if let Some(run) = run_of(registry, e) {
        n.push_child(node_id(run));
        let at = |column: u32| TextPosition {
            node: node_id(run),
            character_index: column as usize,
        };
        let anchor = if te.selection[0] != te.selection[1] {
            te.anchor
        } else {
            te.caret
        };
        n.set_text_selection(TextSelection {
            anchor: at(anchor),
            focus: at(te.caret),
        });
    }
    true
}

/// A text edit: a multi-line field whose text label part is its one text run, with the main
/// caret's selection.
fn text_area(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let (Some(_), Some(te)) = (
        registry.get::<text_edit::UiTextArea>(e),
        registry.get::<line_edit::UiTextEdit>(e),
    ) else {
        return false;
    };
    n.set_role(Role::MultilineTextInput);
    n.set_value(text_of(registry, e));
    let placeholder = line_edit::placeholder(registry, e);
    if !placeholder.is_empty() {
        n.set_placeholder(placeholder);
    }
    if !te.editable {
        n.set_read_only();
    }
    actions(
        n,
        &[
            Action::SetTextSelection,
            Action::ReplaceSelectedText,
            Action::SetValue,
        ],
    );
    if te.context_menu {
        n.add_action(Action::ShowContextMenu);
    }
    leaf(n);
    if let Some(run) = run_of(registry, e) {
        n.push_child(node_id(run));
        let at = |i: usize| TextPosition {
            node: node_id(run),
            character_index: i,
        };
        if let Some((anchor, focus)) = text_edit::a11y_selection(registry, e) {
            n.set_text_selection(TextSelection {
                anchor: at(anchor),
                focus: at(focus),
            });
        }
    }
    true
}

fn numbers(n: &mut Node, r: &UiRange) {
    n.set_numeric_value(r.value);
    n.set_min_numeric_value(r.min);
    n.set_max_numeric_value(r.max);
    n.set_numeric_value_step(if r.step > 0.0 { r.step } else { 1.0 });
}

fn range(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(r) = registry.get::<UiRange>(e) else {
        return false;
    };
    let vertical = if let Some(s) = registry.get::<UiSlider>(e) {
        n.set_role(Role::Slider);
        Some(s.vertical)
    } else if let Some(b) = registry.get::<UiScrollBar>(e) {
        n.set_role(Role::ScrollBar);
        Some(b.vertical)
    } else if registry.get::<UiProgress>(e).is_some()
        || registry.get::<UiTextureProgress>(e).is_some()
    {
        n.set_role(Role::ProgressIndicator);
        leaf(n);
        None
    } else {
        n.set_role(Role::SpinButton);
        None
    };
    if let Some(v) = vertical {
        n.set_orientation(if v {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        });
    }
    numbers(n, r);
    actions(n, &[Action::Increment, Action::Decrement, Action::SetValue]);
    true
}

/// The root of `e`'s tree.
pub(crate) fn root_of(registry: &Registry, e: Entity) -> Entity {
    std::iter::successors(Some(e), |&x| tree::parent(registry, x))
        .last()
        .unwrap_or(e)
}

fn button(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(p) = registry.get::<UiPressable>(e) else {
        return false;
    };
    let role = if registry.get::<UiLink>(e).is_some() {
        let uri = blob_text(registry, e, URI_BLOB);
        if !uri.is_empty() {
            n.set_url(uri);
        }
        Role::Link
    } else if let Some(c) = registry.get::<UiCheck>(e) {
        match (c.style == CHECK_SWITCH, p.group.is_some()) {
            (true, _) => Role::Switch,
            (false, true) => Role::RadioButton,
            (false, false) => Role::CheckBox,
        }
    } else {
        Role::Button
    };
    n.set_role(role);
    label_from_text(registry, e, n);
    if n.label().is_none()
        && let Some(t) = n.tooltip().map(str::to_owned)
    {
        n.set_label(t);
    }
    if p.toggle_mode {
        n.set_toggled(if p.pressed {
            Toggled::True
        } else {
            Toggled::False
        });
    }
    if p.disabled {
        n.set_disabled();
    }
    n.add_action(Action::Click);
    leaf(n);
    true
}

fn menu_item(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(it) = registry.get::<UiMenuItem>(e) else {
        return false;
    };
    n.set_role(match it.checkable {
        CHECKABLE_NONE => Role::MenuItem,
        CHECKABLE_RADIO => Role::MenuItemRadio,
        _ => Role::MenuItemCheckBox,
    });
    label_from_text(registry, e, n);
    if it.checkable != CHECKABLE_NONE {
        n.set_toggled(if it.checked {
            Toggled::True
        } else {
            Toggled::False
        });
    }
    if it.submenu.is_some() {
        n.set_has_popup(HasPopup::Menu);
    }
    if it.disabled {
        n.set_disabled();
    }
    place_in_set(registry, e, n, |c| {
        registry.get::<UiMenuItem>(c).is_some_and(|i| !i.separator)
    });
    n.add_action(Action::Click);
    leaf(n);
    true
}

fn scroll(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    if registry.get::<UiScroll>(e).is_none() {
        return false;
    }
    n.set_role(Role::ScrollView);
    for (name, horizontal) in [(H_SCROLL_PART, true), (V_SCROLL_PART, false)] {
        let Some(r) = part(registry, e, name).and_then(|b| registry.get::<UiRange>(b)) else {
            continue;
        };
        let top = (r.max - r.page).max(r.min);
        if horizontal {
            n.set_scroll_x(r.value);
            n.set_scroll_x_min(r.min);
            n.set_scroll_x_max(top);
        } else {
            n.set_scroll_y(r.value);
            n.set_scroll_y_min(r.min);
            n.set_scroll_y_max(top);
        }
    }
    actions(
        n,
        &[
            Action::ScrollUp,
            Action::ScrollDown,
            Action::ScrollLeft,
            Action::ScrollRight,
            Action::SetScrollOffset,
        ],
    );
    true
}

/// The part `name` of `owner` among its children.
pub(crate) fn part(registry: &Registry, owner: Entity, name: &str) -> Option<Entity> {
    let want = registry.symbol(name)?.0;
    tree::children(registry, owner).into_iter().find(|&c| {
        registry
            .get::<UiPart>(c)
            .is_some_and(|p| p.owner == Some(owner) && p.part == want)
    })
}

fn window(registry: &Registry, e: Entity, n: &mut Node, role: Role) -> bool {
    let Some(w) = registry.get::<UiWindow>(e) else {
        return false;
    };
    n.set_role(role);
    label_from_text(registry, e, n);
    if w.exclusive {
        n.set_modal();
    }
    true
}

fn label(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    if registry.get::<UiLabel>(e).is_none() {
        return false;
    }
    n.set_role(Role::Label);
    n.set_value(text_of(registry, e));
    leaf(n);
    true
}

fn color_rect(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(c) = registry.get::<UiColorRect>(e) else {
        return false;
    };
    n.set_color_value(rgba8(c.color));
    true
}

/// A sub-viewport host shows a UI root: that root's nodes are the host's content.
fn host(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(h) = registry.get::<subviewport::UiSubViewportHost>(e) else {
        return false;
    };
    if let Some(r) = h.root.filter(|&r| registry.get::<UiRoot>(r).is_some()) {
        n.push_child(node_id(r));
    }
    true
}

/// A colour as AccessKit's 8-bit colour.
fn rgba8(c: [f32; 4]) -> luna_platform::accesskit::Color {
    let [red, green, blue, alpha] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    luna_platform::accesskit::Color {
        red,
        green,
        blue,
        alpha,
    }
}

fn say(registry: &Registry, key: &str) -> String {
    crate::text::message(registry, key, luna_i18n::Args::default())
}

fn player(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(v) = registry.get::<video::UiVideo>(e) else {
        return false;
    };
    n.set_role(Role::Video);
    n.set_value(say(
        registry,
        match (v.playing, v.paused) {
            (_, true) => "ui.a11y.video.paused",
            (true, false) => "ui.a11y.video.playing",
            (false, false) => "ui.a11y.video.stopped",
        },
    ));
    true
}
