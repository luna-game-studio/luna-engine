+++
id = "luna-ui::UiTabBar"
summary = "A tab bar: `current` is the index of the current tab among its tabs (-1 none), `offset` the first tab drawn while tabs are clipped."
+++

A tab bar: `current` is the index of the current tab among its tabs (-1 none), `offset` the first tab drawn while tabs are clipped. Tabs wider than `max_tab_width` (0 none) are cut. `alignment` (`ALIGNMENT_*`), `close_policy` (`CLOSE_BUTTON_*`). Tabs move between bars by dragging when both have `drag_to_rearrange` and share a `rearrange_group` other than -1.
