+++
id = "game.spin::Spin"
summary = "Radians per second about the entity's Y axis; the `game.spin.rotate` system turns its `Transform` every fixed step."
+++

## Example: Spin an entity half a turn per second

```eval
import { Transform } from "luna.scene";
import { Spin } from "game.spin";
return luna.registry.spawn([[Transform, {}], [Spin, { speed: Math.PI }]]);
```
