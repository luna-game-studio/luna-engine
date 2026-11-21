+++
id = "luna-ui-kit::UiTabContainer"
summary = "A tab strip and the panel for its selected page."
+++

Attach and reorder UI pages as children of the container. Each new page gets a tab with its local name, and moving a page leaves the current page selected. A prefab may also place pages inside the `pages` part and supply corresponding tabs with custom titles. The strip can be hidden or placed below the pages. With `use_hidden_tabs_for_min_size`, hidden pages also contribute to the container’s minimum size.

Clicking a tab emits `luna.ui_kit.tab_container.clicked` from the container with the tab’s page as `item`.
