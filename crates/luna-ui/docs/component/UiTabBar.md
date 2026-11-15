+++
id = "luna-ui::UiTabBar"
summary = "A tab bar: `current` is the index of the current tab among its tabs (-1 none), `offset` the first tab drawn while tabs are clipped."
+++

A tab bar: `current` is the index of the current tab among its tabs (-1 none), `offset` the first tab drawn while tabs are clipped. Tabs wider than `max_tab_width` (0 none) are cut. `alignment` places the tabs (0 left, 1 centre, 2 right); `close_policy` shows a close button on no tab (0), on the current one (1) or on every tab (2). Tabs move between bars by dragging when both have `drag_to_rearrange` and share a `rearrange_group` other than -1.
