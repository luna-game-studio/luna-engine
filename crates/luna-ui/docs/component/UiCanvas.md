+++
id = "luna-ui::UiCanvas"
summary = "Drawing flags."
+++

## Example: Hide a node and give it half-transparent colors; the next frame lays it out again

```eval
import { UiCanvas, UiModulate, UiNode, UiRoot } from "luna.ui";
const root = luna.registry.query(UiRoot, UiNode)[0];
luna.registry.set(root, UiCanvas, { visible: false });
luna.registry.insert(root, UiModulate, { color: [1, 1, 1, 0.5], self_color: [1, 1, 1, 1] });
return luna.registry.get(root, UiCanvas).visible;
```
