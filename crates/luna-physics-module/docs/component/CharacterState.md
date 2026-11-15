+++
id = "luna-physics-module::CharacterState"
summary = "The character after the last fixed step, written by the module."
+++

The character after the last fixed step, written by the module. `ground_state` 0 on ground, 1 on steep ground, 2 touching something that does not support it, 3 in the air; `ground_entity` the entity it stands on (0 none); `contacts` its active contacts (virtual characters).

## Example: Every character's ground state, velocity and contacts (CharacterState, written each step)

```eval
import { Character, CharacterState } from "luna.physics";
import { Transform } from "luna.scene";
return luna.registry.query(Character).map((e) => ({ entity: e, at: luna.registry.get(e, Transform)?.translation, state: luna.registry.get(e, CharacterState) }));
```
