+++
id = "luna-physics-module::RigidBody"
summary = "A body simulated by `luna.physics`."
+++

A body simulated by `luna.physics`. It starts at the entity's `Transform` (scale is ignored) with the entity's `Velocity`, if any. `shape` is an entity holding the `SHAPE_BLOB` blob (a body naming none gets no body); editing that blob reshapes every body naming it at the next sync-in. A body naming a shape entity that holds no blob yet (an unloaded shape asset, or one whose blob is set later) waits with `PhysicsBody` 0 and is made at the sync-in after the blob arrives; the field keeps a shape asset loaded, and a shape entity only a script variable or a module's own state names is held with `luna-scene::Preload`. `motion_type` is 0 static, 1 kinematic, 2 dynamic, `motion_quality` 0 discrete, 1 linear cast (continuous collision), `layer` an object layer of `PhysicsLayerTable` (`LAYER_NON_MOVING` or `LAYER_MOVING` by default). A `mass` of 0 takes the mass from the shape (density 1000 kg/m³). `allowed_dofs` are the degrees of freedom the body moves in: bits 0-2 translation along X, Y, Z, bits 3-5 rotation around X, Y, Z (63 = all, 0x23 = a body in the XY plane). `group_filter` is the `handle` of the `PhysicsGroupFilter` table that decides which `group_id`/`sub_group_id` pairs collide (`NO_GROUP_FILTER`, `u32::MAX`, for none). Fields left out when the component is written take their defaults: dynamic on `LAYER_MOVING`, mass from the shape, friction 0.2, damping 0.05, gravity factor 1, sleeping allowed, all degrees of freedom, no group filter. `num_velocity_steps_override`/`num_position_steps_override` set the solver iterations of an island this body has a contact in (0 uses the settings; an island runs the most any of its contact bodies and constraints ask for). `events` holds `RigidBody::CONTACTS` for a body whose contacts are sent as `ContactEvent`s; a sensor sends `TriggerEvent`s unless it holds `RigidBody::NO_TRIGGERS`. A pair reports when either body does. Changes after the body exists are applied to it at the next sync-in (a change the body cannot take is logged and ignored); removing `PhysicsBody` rebuilds the body from scratch.

## Example: Drop a 1 m box from 5 m: a shape entity decoded from the shape's JSON, then the body's components

```eval
import { blob } from "luna";
import { codec, RigidBody, Velocity } from "luna.physics";
import { Transform } from "luna.scene";
const shape = luna.registry.spawn([]);
const text = '{"kind": "box", "half_extents": [0.5, 0.5, 0.5]}';
luna.registry.setBlob(shape, blob("luna-scene::value"), Uint8Array.from(text, (c) => c.charCodeAt(0)));
luna.api(codec).decode({ entity: shape, blob: blob("luna-physics-module::shape").id });
const box = luna.registry.spawn([
  [Transform, { translation: [0, 5, 0] }],
  [RigidBody, { shape, motion_type: 2, mass: 1 }],
  [Velocity, {}],
]);
luna.registry.attach(shape, box);
return box;
```

## Example: Remove a body: despawn its entity (its shape, a child, goes with it)

```eval
import { RigidBody } from "luna.physics";
const body = luna.registry.query(RigidBody)[0];
luna.registry.despawn(body);
return luna.registry.get(body, RigidBody) === undefined;
```
