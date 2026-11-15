+++
id = "luna-ui::UiRect"
summary = "Written by `luna.ui`: the rect in the parent's space (before the node's transform)."
+++

## Example: Read a node's placement, transform and laid-out rect

```eval
import { UiNode, UiPlace, UiRect, UiRoot, UiTransform } from "luna.ui";
const root = luna.registry.query(UiRoot, UiNode)[0];
return {
  place: luna.registry.get(root, UiPlace),
  transform: luna.registry.get(root, UiTransform),
  rect: luna.registry.get(root, UiRect),
};
```
