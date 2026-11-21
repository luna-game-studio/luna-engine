+++
id = "luna.ui_kit.widgets.v1.add_tab"
summary = "Adds a tab to a tab bar or attaches a page to a tab container."
+++

Pass the tab bar as `node` with no `page`, or a tab container with a UI page to attach. `title` is a symbol holding the displayed text. Symbol zero gives an empty title. The result's `node` is the tab and its `tab_button` part can bind a translated message. Calling this again with the same page updates its tab title.
