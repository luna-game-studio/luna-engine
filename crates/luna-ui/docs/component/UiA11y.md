+++
id = "luna-ui::UiA11y"
summary = "Overrides a UI node's reader role, live mode, state and actions."
+++

Accessibility overrides: `role` the symbol of a role name (0 keeps the one the node's components give), `live` how changes are spoken (0 off, 1 polite, 2 assertive). The role names are `unknown`, `container`, `static_text`, `panel`, `button`, `default_button`, `link`, `check_box`, `radio_button`, `check_button`, `scroll_bar`, `scroll_view`, `splitter`, `slider`, `spin_button`, `progress_indicator`, `text_field`, `multiline_text_field`, `color_picker`, `table`, `cell`, `row`, `row_group`, `row_header`, `column_header`, `tree`, `tree_item`, `list`, `list_item`, `list_box`, `list_box_option`, `tab_bar`, `tab`, `tab_panel`, `menu_bar`, `menu`, `menu_item`, `menu_item_check_box`, `menu_item_radio`, `image`, `window`, `title_bar`, `dialog`, `tooltip`, `region`, `text_run`, `audio`, `video`; A `UiA11yRole` definition can map another symbol to one of those roles. A polite change is spoken when the screen reader is idle, an assertive one at once.

The accessible name comes from the `luna-ui::a11y_name` UTF-8 blob or from a bound name.
Use the `luna-ui::a11y_description` blob for a longer description and the
`luna-ui::a11y_value` blob for the current value.

`state` is a mask. From bit 0 through bit 10 the properties are checked, unchecked,
mixed, selected, unselected, expanded, collapsed, disabled, read only, required and
multiselectable. A zero mask uses the node's default state.

Set these bit positions in `actions` to offer more actions to the reader.

| Bit | Action | Bit | Action |
| --- | --- | --- | --- |
| 0 | `click` | 11 | `scroll_left` |
| 1 | `focus` | 12 | `scroll_right` |
| 2 | `blur` | 13 | `scroll_up` |
| 3 | `collapse` | 14 | `scroll_into_view` |
| 4 | `expand` | 15 | `scroll_to_point` |
| 5 | `decrement` | 16 | `set_scroll_offset` |
| 6 | `increment` | 17 | `set_text_selection` |
| 7 | `hide_tooltip` | 18 | `set_sequential_focus_navigation_starting_point` |
| 8 | `show_tooltip` | 19 | `set_value` |
| 9 | `replace_selected_text` | 20 | `show_context_menu` |
| 10 | `scroll_down` | | |

An `action` event reports the reader's request. A system can implement the action
by checking `source` and the action symbol in `i[0]`. Text or numeric values travel
in the payload. Points and selection indices travel in `f[0]` and `f[1]`.
