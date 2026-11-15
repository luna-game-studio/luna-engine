//! Roles, and what each widget tells a screen reader: its role, name, value, state and actions
//! (Godot's per-control accessibility updates). A widget adds itself with one line in
//! [`WIDGETS`].

use luna_ecs::{Entity, Registry, Symbol};
use luna_platform::accesskit::{
    Action, CustomAction, HasPopup, Node, Orientation, Role, TextPosition, TextSelection, Toggled,
};

use super::node_id;
use crate::text::{TEXT_BLOB, UiLabel};
use crate::widgets::button::{CHECK_SWITCH, URI_BLOB, UiCheck, UiLink, UiPressable};
use crate::widgets::color_picker::{
    UiColorPicker, UiColorPickerButton, UiColorPickerParts, UiColorPickerState, UiColorSwatch,
};
use crate::widgets::graph_connect::{self, CONNECTIONS_BLOB, TYPE_NAMES_BLOB};
use crate::widgets::graph_node::{self, SLOTS_BLOB};
use crate::widgets::menu::{CHECKABLE_NONE, CHECKABLE_RADIO, UiMenu, UiMenuItem};
use crate::widgets::menu_button::{UiMenuBar, UiMenuButton, UiOptionButton};
use crate::widgets::range::{UiProgress, UiRange, UiScrollBar, UiSlider, UiTextureProgress};
use crate::widgets::tab_container::UiTabContainer;
use crate::widgets::tabs::{UiTab, UiTabBar};
use crate::widgets::visuals::{UiColorRect, UiNinePatch, UiPanel, UiTextureRect};
use crate::widgets::{
    code_edit, code_edit_assist, color, dialog, file_dialog, item_list, line_edit, rich_text,
    spin_box, split, subviewport, text_edit, tree_a11y, video,
};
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
        &[code_edit::UiCodeEdit::NAME, text_edit::UiTextArea::NAME],
        |w, e, n| {
            has::<code_edit::UiCodeEdit>(w, e)
                && text_area(w, e, n)
                && code_edit_assist::describe_editor(w, e, n)
        },
    ),
    (
        &[UiPart::NAME, code_edit_assist::UiCompletionOption::NAME],
        code_edit_assist::describe_popup,
    ),
    (
        &[code_edit_assist::UiCompletionOption::NAME],
        code_edit_assist::describe_option,
    ),
    (
        &[text_edit::UiTextArea::NAME, line_edit::UiTextEdit::NAME],
        text_area,
    ),
    (&[line_edit::UiTextEdit::NAME], text_field),
    (&[spin_box::UiSpinBox::NAME, UiRange::NAME], spin),
    (&[split::UiSplitDragger::NAME, UiSplit::NAME], dragger),
    (&[UiRange::NAME, UiSlider::NAME, UiScrollBar::NAME], range),
    (&[UiColorSwatch::NAME, UiPressable::NAME], swatch),
    (
        &[UiColorPickerButton::NAME, UiPressable::NAME],
        color_button,
    ),
    (&[UiPressable::NAME, UiCheck::NAME, UiLink::NAME], button),
    (&[UiFoldable::NAME], foldable),
    (&[UiTab::NAME, UiTabBar::NAME], tab),
    (&[UiTabBar::NAME], tab_bar),
    (&[UiTabContainer::NAME], tab_page),
    (
        &[file_dialog::UiFileEntry::NAME, item_list::UiListItem::NAME],
        file_entry,
    ),
    (&[item_list::UiListItem::NAME], list_item),
    (&[item_list::UiItemList::NAME], list),
    (&[UiMenuItem::NAME], menu_item),
    (&[UiTree::NAME], tree_a11y::describe_tree),
    (&[UiTreeItem::NAME], tree_a11y::describe_item),
    (&[UiMenu::NAME], |w, e, n| {
        has::<UiMenu>(w, e) && set_role(n, Role::Menu)
    }),
    (&[UiMenuBar::NAME], |w, e, n| {
        has::<UiMenuBar>(w, e) && set_role(n, Role::MenuBar)
    }),
    (&[UiScroll::NAME], scroll),
    (&[file_dialog::UiFileDialog::NAME], file_dialog),
    (&[dialog::UiDialog::NAME], |w, e, n| {
        has::<dialog::UiDialog>(w, e) && window(w, e, n, Role::Dialog)
    }),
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
    (&[UiColorPicker::NAME, UiColorPickerState::NAME], picker),
    (&[UiGraphNode::NAME, UiGraphElement::NAME], graph_node),
    (&[UiGraphFrame::NAME, UiGraphElement::NAME], graph_frame),
    (&[UiGraphEdit::NAME], |w, e, n| {
        has::<UiGraphEdit>(w, e) && set_role(n, Role::Group)
    }),
    (&[UiColorPickerState::NAME], color_shape),
];

/// Blobs the descriptions read.
pub(crate) const BLOBS: &[&str] = &[
    TEXT_BLOB,
    URI_BLOB,
    line_edit::PLACEHOLDER_BLOB,
    SLOTS_BLOB,
    CONNECTIONS_BLOB,
    TYPE_NAMES_BLOB,
    CELLS_BLOB,
    CELL_TEXT_BLOB,
    text_edit::CARETS_BLOB,
    code_edit_assist::CODE_HINT_BLOB,
];

/// The nodes whose description reads `e`'s state beyond its parent and children: a colour
/// picker's shape controls, and a graph edit's slots (their port type names).
pub(crate) fn dependents(registry: &Registry, e: Entity) -> Vec<Entity> {
    if let Some(x) = registry.get::<UiColorPickerParts>(e) {
        return [x.main, x.bar].into_iter().flatten().collect();
    }
    if registry.get::<UiGraphEdit>(e).is_some() {
        let nodes = tree::children(registry, e).into_iter();
        let nodes = nodes.filter(|&n| registry.get::<UiGraphNode>(n).is_some());
        return nodes
            .flat_map(|n| graph_node::slot_children(registry, n))
            .collect();
    }
    Vec::new()
}

/// What node `e` is within its parent, as the parent tells it (Godot's container name): a
/// graph node's child is one of its slots.
pub(crate) fn in_container(registry: &Registry, e: Entity, n: &mut Node) {
    let Some(p) = tree::parent(registry, e) else {
        return;
    };
    if registry.get::<UiGraphNode>(p).is_none() {
        return;
    }
    let slots = graph_node::slot_children(registry, p);
    if let Some(i) = slots.iter().position(|&c| c == e) {
        n.set_description(slot_text(registry, p, i, false));
    }
}

/// Whether `e` is among its parent's children for a reader: shown nodes but menu separators,
/// and the tabs that are not hidden (a tab bar hides tabs scrolled out of view).
pub(crate) fn listed(registry: &Registry, e: Entity) -> bool {
    if let Some(t) = registry.get::<UiTab>(e) {
        return !t.hidden;
    }
    registry.get::<UiCanvas>(e).is_none_or(|c| c.visible)
        && registry.get::<UiMenuItem>(e).is_none_or(|i| !i.separator)
}

/// The item a reader's focus goes to while `e` holds the keyboard focus: a list's current
/// item, a tab bar's current tab, a menu's highlighted item.
pub(crate) fn focused_item(registry: &Registry, e: Entity) -> Option<Entity> {
    if registry.get::<item_list::UiItemList>(e).is_some() {
        return registry.get::<item_list::UiItemListState>(e)?.current;
    }
    if let Some(b) = registry.get::<UiTabBar>(e) {
        let tabs = widgets::tabs::tab_list(registry, e);
        return tabs.get(usize::try_from(b.current).ok()?).copied();
    }
    if let Some(row) = tree_a11y::focused_row(registry, e) {
        return Some(row);
    }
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

fn spin(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let (Some(_), Some(r)) = (
        registry.get::<spin_box::UiSpinBox>(e),
        registry.get::<UiRange>(e),
    ) else {
        return false;
    };
    n.set_role(Role::SpinButton);
    numbers(n, r);
    if r.page > 0.0 {
        n.set_numeric_value_jump(r.page);
    }
    actions(n, &[Action::Increment, Action::Decrement]);
    true
}

fn dragger(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(d) = registry.get::<split::UiSplitDragger>(e) else {
        return false;
    };
    n.set_role(Role::Splitter);
    if let Some(p) = tree::parent(registry, e) {
        let offsets = split::split_offsets(registry, p);
        if let Some(&o) = offsets.get(d.index as usize) {
            n.set_numeric_value(o as f64);
        }
        if let Some(s) = registry.get::<UiSplit>(p) {
            // The bar between side-by-side panes stands upright.
            n.set_orientation(if s.vertical {
                Orientation::Horizontal
            } else {
                Orientation::Vertical
            });
        }
    }
    actions(n, &[Action::Increment, Action::Decrement, Action::SetValue]);
    true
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
    } else if dialog::dialog_ok_button(registry, root_of(registry, e)) == Some(e) {
        Role::DefaultButton
    } else {
        Role::Button
    };
    n.set_role(role);
    if registry.get::<UiMenuButton>(e).is_some() {
        n.set_has_popup(HasPopup::Menu);
    } else if registry.get::<UiOptionButton>(e).is_some() {
        n.set_has_popup(HasPopup::Listbox);
    }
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

fn foldable(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(f) = registry.get::<UiFoldable>(e) else {
        return false;
    };
    n.set_role(Role::Button);
    label_from_text(registry, e, n);
    n.set_expanded(!f.folded);
    actions(n, &[Action::Click, Action::Expand, Action::Collapse]);
    true
}

fn tab(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(t) = registry.get::<UiTab>(e) else {
        return false;
    };
    n.set_role(Role::Tab);
    label_from_text(registry, e, n);
    let Some(bar) = tree::parent(registry, e) else {
        return true;
    };
    let tabs = widgets::tabs::tab_list(registry, bar);
    let current = registry.get::<UiTabBar>(bar).map_or(-1, |b| b.current);
    n.set_selected(tabs.iter().position(|&x| x == e).map(|i| i as i32) == Some(current));
    place_in_set(registry, e, n, |c| registry.get::<UiTab>(c).is_some());
    if let Some(page) = t.page {
        n.push_controlled(node_id(page));
    }
    if t.disabled {
        n.set_disabled();
    }
    actions(n, &[Action::Click, Action::Focus, Action::ScrollIntoView]);
    leaf(n);
    true
}

fn tab_bar(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    registry.get::<UiTabBar>(e).is_some() && set_role(n, Role::TabList)
}

/// A page of a tab container.
fn tab_page(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(c) = tree::parent(registry, e) else {
        return false;
    };
    if registry.get::<UiTabContainer>(c).is_none()
        || !widgets::tab_container::pages(registry, c).contains(&e)
    {
        return false;
    }
    n.set_role(Role::TabPanel);
    true
}

fn list(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(l) = registry.get::<item_list::UiItemList>(e) else {
        return false;
    };
    n.set_role(Role::ListBox);
    if l.select_mode != item_list::LIST_SELECT_SINGLE {
        n.set_multiselectable();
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

fn list_item(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(it) = registry.get::<item_list::UiListItem>(e) else {
        return false;
    };
    n.set_role(Role::ListBoxOption);
    label_from_text(registry, e, n);
    n.set_selected(it.selected);
    if it.disabled {
        n.set_disabled();
    }
    place_in_set(registry, e, n, |c| {
        registry.get::<item_list::UiListItem>(c).is_some()
            && registry.get::<UiCanvas>(c).is_none_or(|v| v.visible)
    });
    actions(
        n,
        &[
            Action::Click,
            Action::Focus,
            Action::Blur,
            Action::ScrollIntoView,
        ],
    );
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

/// What a reader calls colour `c`: its code.
fn color_name(registry: &Registry, c: [f32; 4]) -> String {
    let code = color::to_html(c, c[3] < 1.0);
    let args = luna_i18n::args! { code: code };
    crate::text::message(registry, "ui.color_picker.color", args)
}

fn swatch(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(s) = registry.get::<UiColorSwatch>(e) else {
        return false;
    };
    button(registry, e, n);
    n.set_label(color_name(registry, s.color));
    n.set_color_value(rgba8(s.color));
    true
}

fn color_button(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(b) = registry.get::<UiColorPickerButton>(e) else {
        return false;
    };
    button(registry, e, n);
    if n.label().is_none() {
        n.set_label(color_name(registry, b.color));
    }
    n.set_has_popup(HasPopup::Dialog);
    n.set_color_value(rgba8(b.color));
    true
}

fn picker(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(p) = registry.get::<UiColorPicker>(e) else {
        return false;
    };
    n.set_role(Role::ColorWell);
    n.set_color_value(rgba8(p.color));
    true
}

/// Per picker shape: the message naming the main control and the components it sets, and the
/// bar's message and component (0..3 HSV, 3..6 OKHSL; `usize::MAX` none).
type Shape = (&'static str, &'static [usize], &'static str, usize);
const SHAPES: [Shape; 7] = [
    (
        "ui.color_picker.plane.sv",
        &[1, 2],
        "ui.color_picker.channel.hue",
        0,
    ),
    ("ui.color_picker.plane.hsv", &[0, 1, 2], "", usize::MAX),
    (
        "ui.color_picker.plane.hs",
        &[0, 1],
        "ui.color_picker.channel.value",
        2,
    ),
    (
        "ui.color_picker.plane.hs",
        &[3, 4],
        "ui.color_picker.channel.lightness",
        5,
    ),
    ("", &[], "", usize::MAX),
    (
        "ui.color_picker.plane.hs",
        &[3, 4],
        "ui.color_picker.channel.lightness",
        5,
    ),
    (
        "ui.color_picker.plane.hl",
        &[3, 5],
        "ui.color_picker.channel.saturation",
        4,
    ),
];
/// The messages telling each component's value, by component.
const COMPONENTS: [&str; 6] = [
    "ui.color_picker.component.hue",
    "ui.color_picker.component.saturation",
    "ui.color_picker.component.value",
    "ui.color_picker.component.hue",
    "ui.color_picker.component.saturation",
    "ui.color_picker.component.lightness",
];

/// Component `i` in its unit (hue in degrees, the others in percent) and its maximum.
fn component(st: &UiColorPickerState, i: usize) -> (f64, f64) {
    let v = if i < 3 { st.hsv[i] } else { st.okhsl[i - 3] } as f64;
    let max = if i.is_multiple_of(3) { 360.0 } else { 100.0 };
    ((v * max).round(), max)
}

/// A colour picker's shape controls: the main one a two-dimensional slider (a group telling
/// its values), the bar a slider.
fn color_shape(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    // The shape box sits three levels below its picker.
    let up = std::iter::successors(tree::parent(registry, e), |&a| tree::parent(registry, a));
    let Some(p) = up.take(4).find(|&a| has::<UiColorPicker>(registry, a)) else {
        return false;
    };
    let (Some(x), Some(cp), Some(st)) = (
        registry.get::<UiColorPickerParts>(p),
        registry.get::<UiColorPicker>(p),
        registry.get::<UiColorPickerState>(p),
    ) else {
        return false;
    };
    let Some(&(main_name, main, bar_name, bar)) = SHAPES.get(cp.shape as usize) else {
        return false;
    };
    if x.main == Some(e) {
        n.set_role(Role::Group);
        n.set_label(say(registry, main_name));
        let parts: Vec<String> = main
            .iter()
            .map(|&i| {
                let value = component(st, i).0 as i64;
                let args = luna_i18n::args! { value: value };
                crate::text::message(registry, COMPONENTS[i], args)
            })
            .collect();
        n.set_value(parts.join(", "));
        return true;
    }
    if x.bar == Some(e) && bar != usize::MAX {
        let (v, max) = component(st, bar);
        n.set_role(Role::Slider);
        n.set_label(say(registry, bar_name));
        n.set_orientation(Orientation::Vertical);
        n.set_numeric_value(v);
        n.set_min_numeric_value(0.0);
        n.set_max_numeric_value(max);
        return true;
    }
    false
}

/// luna-ui's message `key` in the active language, without arguments.
fn say(registry: &Registry, key: &str) -> String {
    crate::text::message(registry, key, luna_i18n::Args::default())
}

fn file_dialog(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(d) = registry.get::<file_dialog::UiFileDialog>(e) else {
        return false;
    };
    window(registry, e, n, Role::Dialog);
    if n.label().is_none()
        && let Some(title) = file_dialog::TITLES.get(d.file_mode as usize)
    {
        n.set_label(say(registry, title));
    }
    true
}

fn file_entry(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(f) = registry.get::<file_dialog::UiFileEntry>(e) else {
        return false;
    };
    list_item(registry, e, n);
    n.set_description(say(
        registry,
        if f.dir {
            "ui.a11y.folder"
        } else {
            "ui.a11y.file"
        },
    ));
    true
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

/// Graph element `e` as a group: its title and whether it is selected.
fn element(registry: &Registry, e: Entity, n: &mut Node) {
    n.set_role(Role::Group);
    label_from_text(registry, e, n);
    if let Some(el) = registry.get::<UiGraphElement>(e) {
        n.set_selected(el.selected);
    }
}

/// The messages naming the graph node actions a reader runs on the selected slot, by id:
/// connect its input or output port (start or end a keyboard connection there), follow its
/// input or output.
pub(crate) const SLOT_ACTIONS: [&str; 4] = [
    "ui.a11y.graph.edit_input",
    "ui.a11y.graph.edit_output",
    "ui.a11y.graph.follow_input",
    "ui.a11y.graph.follow_output",
];

fn graph_node(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    let Some(node) = registry.get::<UiGraphNode>(e) else {
        return false;
    };
    element(registry, e, n);
    if let Some(g) = tree::parent(registry, e) {
        let mut fed: Vec<Entity> = graph_connect::graph_connections(registry, g)
            .into_iter()
            .filter(|c| c.from == e)
            .map(|c| c.to)
            .collect();
        fed.dedup();
        for t in fed {
            n.push_flow_to(node_id(t));
        }
    }
    if let Ok(i) = usize::try_from(node.selected_slot) {
        n.set_description(slot_text(registry, e, i, true));
    }
    for (id, name) in SLOT_ACTIONS.iter().enumerate() {
        n.push_custom_action(CustomAction {
            id: id as i32,
            description: say(registry, name).into(),
        });
    }
    n.add_action(Action::CustomAction);
    true
}

fn graph_frame(registry: &Registry, e: Entity, n: &mut Node) -> bool {
    if !has::<UiGraphFrame>(registry, e) {
        return false;
    }
    element(registry, e, n);
    true
}

/// Slot `i` of graph node `node`: its place, its ports' types and, with `links`, the nodes
/// its ports are connected to.
fn slot_text(registry: &Registry, node: Entity, i: usize, links: bool) -> String {
    let count = graph_node::slot_children(registry, node).len();
    let slot = luna_i18n::args! { index: i + 1, count: count };
    let mut out = crate::text::message(registry, "ui.a11y.graph.slot", slot);
    let Some(slot) = graph_node::graph_slot(registry, node, i as i32) else {
        return out;
    };
    let g = tree::parent(registry, node);
    let connections = g.map_or(vec![], |g| graph_connect::graph_connections(registry, g));
    for (output, on, kind) in [
        (false, slot.enable_left, slot.type_left),
        (true, slot.enable_right, slot.type_right),
    ] {
        if !on {
            continue;
        }
        let side = if output {
            "ui.a11y.graph.output"
        } else {
            "ui.a11y.graph.input"
        };
        let name = g.and_then(|g| graph_connect::graph_type_name(registry, g, kind));
        let port = luna_i18n::args! { type: name.unwrap_or_else(|| kind.to_string()) };
        out += ", ";
        out += &crate::text::message(registry, side, port);
        let ports = graph_node::graph_ports(registry, node, output);
        let Some(port) = ports.iter().position(|p| p.slot == i as i32) else {
            continue;
        };
        let others: Vec<String> = connections
            .iter()
            .filter_map(|c| match output {
                true => (c.from == node && c.from_port == port as i32).then_some(c.to),
                false => (c.to == node && c.to_port == port as i32).then_some(c.from),
            })
            .map(|o| text_of(registry, o))
            .collect();
        if links && !others.is_empty() {
            let nodes = luna_i18n::args! { nodes: others.join(", ") };
            out += " ";
            out += &crate::text::message(registry, "ui.a11y.graph.connected", nodes);
        }
    }
    out
}
