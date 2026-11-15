+++
id = "luna-physics-module::Character"
summary = "A character of `luna.physics`: `kind` is `CHARACTER_VIRTUAL` or `CHARACTER_RIGID`, `shape` its shape entity (a child of the character's)."
+++

A character of `luna.physics`: `kind` is `CHARACTER_VIRTUAL` or `CHARACTER_RIGID`, `shape` its shape entity (a child of the character's), `layer` the object layer it collides as. The entity's `Transform` follows the character; moving the `Transform` teleports it. Despawning the entity removes the character.

## Example: A capsule character standing at z = 3: a shape entity and the Character component

```eval
import { blob } from "luna";
import { codec, Character, CharacterInput } from "luna.physics";
import { Transform } from "luna.scene";
const shape = luna.registry.spawn([]);
const text = '{"kind": "capsule", "half_height": 0.5, "radius": 0.3}';
luna.registry.setBlob(shape, blob("luna-scene::value"), Uint8Array.from(text, (c) => c.charCodeAt(0)));
luna.api(codec).decode({ entity: shape, blob: blob("luna-physics-module::shape").id });
const character = luna.registry.spawn([
  [Transform, { translation: [0, 1, 3] }],
  [Character, { shape }],
  [CharacterInput, {}],
]);
luna.registry.attach(shape, character);
return character;
```

## Example: Remove a character: despawn its entity

```eval
import { Character } from "luna.physics";
const character = luna.registry.spawn([[Character, {}]]);
luna.registry.despawn(character);
return luna.registry.query(Character).includes(character);
```
