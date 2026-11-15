+++
id = "luna-ui::UiMenuState"
summary = "A popup menu's state, written by `luna.ui`: its highlighted item, open submenu and timers."
+++

A popup menu's state, written by `luna.ui`. `focused` is the highlighted item (index, -1 none); `active_submenu` the item whose submenu is open; `submenu_over` the submenu item the timer runs for; `index` this menu's item in its parent menu while open as a submenu. Times are `Time::elapsed` seconds (below 0: the timer is stopped).
