+++
id = "luna.ui.tabs.v1.move_tab"
summary = "Moves tab `from` of tab bar `node` to index `to`; the current tab follows its tab and nothing is emitted."
+++

Moves tab `from` of tab bar `node` to index `to`; the current tab follows its tab and nothing is emitted. On a tab container this moves the page and its tab. `NOT_FOUND` if `node` is no tab bar or tab container, `INVALID` if `from` or `to` is out of range.
