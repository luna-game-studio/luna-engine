+++
id = "luna-ui::UiTabBarState"
summary = "A tab bar's state, written by `luna.ui`: the `previous` current tab."
+++

A tab bar's state, written by `luna.ui`: the `previous` current tab, the tab under the pointer (`hover`) and the one whose right button (`rb_hover`) or close button (`cb_hover`) it is over (-1 none), the offset arrow it is over (`arrow`: 0 decrement, 1 increment, -1 none), a current tab set before the bar had tabs (`queued`, -2 none), where a valid drop would land (`drop_x`, in the bar's rect space, while `drop_valid`), since when a drag hovers a tab that is not current (`hover_since`, `Time::elapsed`, -1 none), the width the offset was last kept in range for (`width`), whether the bar has been in a root's tree or had its tab count set (`initialized`), is in one (`entered`), and whether a press armed the right button (`rb_pressing`) or close button (`cb_pressing`).
