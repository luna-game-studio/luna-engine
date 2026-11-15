+++
id = "luna-physics-module::CharacterInput"
summary = "What the character should do: `velocity` is the desired horizontal velocity (m/s, the component along up is ignored)."
+++

What the character should do: `velocity` is the desired horizontal velocity (m/s, the component along up is ignored), `jump` a jump speed (m/s) used up at the next step the character stands on the ground.

## Example: Walk every character along +x at 2 m/s and jump at 4 m/s; the input stays until changed

```eval
import { Character, CharacterInput } from "luna.physics";
const moved = luna.registry.query(Character);
for (const e of moved) luna.registry.insert(e, CharacterInput, { velocity: [2, 0, 0], jump: 4 });
return moved;
```
