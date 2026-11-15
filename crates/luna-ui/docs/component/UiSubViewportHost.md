+++
id = "luna-ui::UiSubViewportHost"
summary = "Shows `root` in the node (an offscreen UI root, or a `GpuTexture` render target) and routes input into it."
+++

Shows `root` in the node (an offscreen UI root, or a `GpuTexture` render target) and routes input into it. With `stretch` the root is sized to the node's size divided by `shrink` (truncated, at least 1; a UI root's target texture follows at its scale) and drawn over the whole node, and pointer positions reach it divided by `shrink`; without it the root keeps its size, is drawn at that size from the node's top-left and gives the node its minimum size. With `mouse_target` drops during a drag land on the host instead of on the root's nodes.
