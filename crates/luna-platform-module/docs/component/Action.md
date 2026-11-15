+++
id = "luna-platform-module::Action"
summary = "A named input action, driven by the bindings in its `BINDINGS` blob and updated in `First`."
+++

A named input action, driven by the bindings in its `BINDINGS` blob and updated in `First`. `presses` and `releases` count every press and release so far.

## Example: Every action with its set, bindings (one per line of its bindings blob) and state

```eval
import { blob } from "luna";
import { Action, ActionSet } from "luna.platform";
import { Hierarchy } from "luna.core";
const bindings = blob("luna-platform-module::bindings");
const actions = {};
for (const e of luna.registry.query(Action)) {
  const a = luna.registry.get(e, Action);
  const parent = luna.registry.get(e, Hierarchy)?.parent;
  const set = parent ? luna.registry.get(parent, ActionSet) : undefined;
  actions[luna.registry.symbolName(a.name)] = {
    set: set && luna.registry.symbolName(set.name),
    bindings: String.fromCharCode(...(luna.registry.blob(e, bindings) ?? [])).split("\n"),
    pressed: a.pressed !== 0,
    strength: a.strength,
  };
}
return actions;
```

## Example: Add the action `dash` to the gameplay set, bound to Left Shift and a gamepad button

```eval
import { blob } from "luna";
import { Action, ActionSet } from "luna.platform";
const gameplay = luna.registry.query(ActionSet).find((e) => luna.registry.symbolName(luna.registry.get(e, ActionSet).name) === "gameplay");
const dash = luna.registry.spawn([[Action, { name: luna.registry.symbol("dash"), deadzone: 0.5 }]]);
const text = "code:ShiftLeft\npad:east";
luna.registry.setBlob(dash, blob("luna-platform-module::bindings"), Uint8Array.from(text, (c) => c.charCodeAt(0)));
luna.registry.attach(dash, gameplay);
return dash;
```
