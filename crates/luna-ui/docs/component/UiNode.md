+++
id = "luna-ui::UiNode"
summary = "Marks a UI node and holds its `flags` (1 top level, 2 part); its links are the Registry's `Hierarchy`."
+++

## Example: Move a node under another one, in front of its first child; detach takes it out

```eval
import { UiKind, UiNode, UiRoot } from "luna.ui";
import { Hierarchy } from "luna.core";
const screen = luna.registry.query(UiRoot, UiNode)[0];
const box = luna.registry.spawn([[UiKind, { kind: luna.registry.symbol("vbox") }]]);
const label = luna.registry.spawn([[UiKind, { kind: luna.registry.symbol("label") }]]);
luna.registry.attach(box, screen);
luna.registry.attach(label, box);
const button = luna.registry.spawn([[UiKind, { kind: luna.registry.symbol("button") }]]);
luna.registry.attach(button, box, label);
return luna.registry.get(box, Hierarchy).first_child === button;
```
