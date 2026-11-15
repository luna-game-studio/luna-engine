+++
id = "luna-physics-module::PhysicsHair"
summary = "A groom on its entity: `strands` strands of `segments` rods, `length` long."
+++

A groom on its entity: `strands` strands of `segments` rods, `length` long, rooted on the upper part of a sphere of `radius` around the entity's origin and growing outward. The hair follows the entity's `Transform`; removing the component removes the hair.

## Example: Grow 128 strands of 0.3 m hair on a 0.1 m head at 2 m

```eval
import { PhysicsHair } from "luna.physics_hair";
import { Transform } from "luna.scene";
return luna.registry.spawn([
  [Transform, { translation: [0, 2, 0] }],
  [PhysicsHair, { strands: 128, segments: 8, length: 0.3, radius: 0.1 }],
]);
```

## Example: Remove the hair from every head that has some

```eval
import { PhysicsHair } from "luna.physics_hair";
const heads = luna.registry.query(PhysicsHair);
for (const e of heads) luna.registry.remove(e, PhysicsHair);
return heads;
```
