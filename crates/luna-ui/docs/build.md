+++
id = "op.ui.build"
summary = "Build a UI from nodes: spawn widgets under the screen root, set their props and check the layout."
keywords = ["ui", "widget", "button", "label", "layout"]
refs = [
    "luna-ui::UiKind",
    "luna-ui::UiPlace",
    "luna-ui::UiRoot",
    "luna-ui::UiRect",
    "ui.layout.explain",
    "ui.input.click",
    "luna-ui::UiEvent",
]
+++

A laid-out UI tree an agent can inspect and click.

1. In `script.eval`, spawn an entity with `luna-ui::UiKind` (the kind's symbol,
   `luna.registry.symbol("button")`) and attach it under a node with `luna.registry.attach`; the
   next frame makes it a node of that kind with its components.
2. Change props with `luna.registry.set` on its `luna-ui::*` components (`UiPlace`, `UiCanvas`,
   ...); move nodes with `luna.registry.attach` and `luna.registry.detach`.
3. Read the tree by walking `Hierarchy` from `luna.registry.query(UiRoot, UiNode)` and the laid-out
   rects from `luna-ui::UiRect`; `ui.layout.explain` says why a node got its size.
4. Click with `ui.input.click` and read the resulting events with
   `luna.registry.events(UiEvent, since)`.

## Example: A button on the screen; the next frame makes it a node and lays it out

```eval
import { UiKind, UiNode, UiPlace, UiRoot } from "luna.ui";
const screen = luna.registry.query(UiRoot, UiNode)[0];
const button = luna.registry.spawn([
  [UiKind, { kind: luna.registry.symbol("button") }],
  [UiPlace, { offsets: [10, 10, 130, 40] }],
]);
luna.registry.attach(button, screen);
return { button, stats: luna.invoke("ui.stats", {}) };
```
