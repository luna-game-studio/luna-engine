+++
id = "luna-ui::UiTabContainer"
summary = "A tab container: its bar sits at `tabs_position` (`POSITION_*`) unless `!tabs_visible`; `popup` (a popup window) is opened by the menu button at the bar's end."
+++

A tab container: its bar sits at `tabs_position` (`POSITION_*`) unless `!tabs_visible`; `popup` (a popup window) is opened by the menu button at the bar's end. Pages move between containers by dragging when both have `drag_to_rearrange` and their bars share a rearrange group. With `use_hidden_tabs_for_min_size` every page counts for the minimum size. Written by `luna.ui`: `setup_current` (a current tab set out of a root's tree, -2 none), `last_current` (the current tab the pages show) and `entered` (in a root's tree).
