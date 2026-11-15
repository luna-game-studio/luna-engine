+++
id = "luna.ui.tabs.v1.select"
summary = "Makes tab `tab` of tab bar or tab container `node` current (-1: none, when deselection is enabled or no tab can be selected), as Godot's `set_current_tab`."
+++

Makes tab `tab` of tab bar or tab container `node` current (-1: none, when deselection is enabled or no tab can be selected), as Godot's `set_current_tab`: `tab_selected`, then `tab_changed` when the tab changed (a tab container sends them again with `item` the page). A tab container out of a root's tree keeps the tab until it enters one. Cause api. `NOT_FOUND` if `node` is no tab bar or tab container, `INVALID` if `tab` is out of range or deselection is not allowed.
