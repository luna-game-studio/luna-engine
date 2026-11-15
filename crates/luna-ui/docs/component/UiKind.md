+++
id = "luna-ui::UiKind"
summary = "The widget kind (an interned name)."
+++

## Example: A 100 x 30 control at (10, 10) on the screen root: it gets its kind's components next frame

```eval
import { UiKind, UiNode, UiPlace, UiRoot } from "luna.ui";
const screen = luna.registry.query(UiRoot, UiNode)[0];
const control = luna.registry.spawn([
  [UiKind, { kind: luna.registry.symbol("control") }],
  [UiPlace, { offsets: [10, 10, 110, 40] }],
]);
luna.registry.attach(control, screen);
return control;
```
