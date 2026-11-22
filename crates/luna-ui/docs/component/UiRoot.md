+++
id = "luna-ui::UiRoot"
summary = "A tree root: the screen, an embedded window, an offscreen target or a world panel."
+++

A tree root: the screen, an embedded window, an offscreen target or a world panel. `size` is logical; `luna.ui` writes it for the screen.

## Example: The UI nodes in tree order with kind, depth and rect, from every root

```eval
import { UiKind, UiNode, UiRect, UiRoot } from "luna.ui";
const nodes = [];
const walk = (e, depth) => {
  const kind = luna.registry.get(e, UiKind);
  nodes.push({ entity: e, depth, kind: kind?.kind, rect: luna.registry.get(e, UiRect) });
  for (const c of luna.registry.children(e)) {
    if (luna.registry.get(c, UiNode)) walk(c, depth + 1);
  }
};
for (const root of luna.registry.query(UiRoot, UiNode)) walk(root, 0);
return nodes.slice(0, 50);
```
