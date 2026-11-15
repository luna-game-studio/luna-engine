+++
id = "luna.ui.foldable.v1.title_bar_control"
summary = "With `add` 1 moves UI node `control` into the title bar of foldable container `node`, after its other title-bar controls (a part `title_bar` of `node`)."
+++

With `add` 1 moves UI node `control` into the title bar of foldable container `node`, after its other title-bar controls (a part `title_bar` of `node`); with 0 takes it out, leaving it without a parent. `NOT_FOUND` if `node` is no foldable container, `INVALID` if `control` cannot be added (not a UI node, or it holds `node`) or removed (not in the title bar).
