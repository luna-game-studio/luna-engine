+++
id = "op.platform.simulate_input"
summary = "Drive the game with simulated keys, pointer and gamepad events, and read the result as actions."
keywords = ["input", "keyboard", "mouse", "press key", "automation", "test input"]
refs = [
    "luna-platform-module::Action",
    "luna-platform-module::ActionSet",
    "platform.input.simulate",
]
+++

Gameplay sees the same input it would get from a player.

1. In `script.eval`, list the actions: `luna-platform-module::Action` entities under their
   `ActionSet`, with their bindings one per line in the blob `luna-platform-module::bindings`;
   change bindings by writing that blob, add an action by spawning one under its set.
2. Send events with `platform.input.simulate` (key down/up, pointer move and buttons, wheel,
   gamepad, text).
3. Read what gameplay sees: the `luna-platform-module::Action` entities (`pressed`, `just_pressed`,
   `strength`), `KeyboardState` and `PointerState` on the `luna.platform` singleton, and the
   `InputEvent` channel.

## Example: Which actions are pressed now

```eval
import { Action } from "luna.platform";
const pressed = [];
for (const e of luna.registry.query(Action)) {
  const a = luna.registry.get(e, Action);
  if (a.pressed) pressed.push(luna.registry.symbolName(a.name));
}
return pressed;
```
