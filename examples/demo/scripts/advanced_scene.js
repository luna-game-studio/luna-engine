// The advanced physics scene the demo smoke tests build with one `script.eval`, in front of the
// default camera: a jointed chain, a walking character, a cloth, a rope, a soft sphere and a soft
// cube, a car driving in circles, a falling ragdoll and a head with hair. Returns the entities the
// smokes check, by name.
import { blob, utf8 } from "luna";
import {
  Character,
  CharacterInput,
  codec,
  HingeJoint,
  PhysicsJoint,
  PointJoint,
  RigidBody,
  Velocity,
  VehicleInput,
} from "luna.physics";
import { PhysicsHair } from "luna.physics_hair";
import { Transform } from "luna.scene";

const origin = typeof systemsOrigin === "undefined" ? [0, 0, 0] : systemsOrigin;
const location = (x, y, z) => [x + origin[0], y + origin[1], z + origin[2]];

// A shape entity made from the shape's JSON by the codec entity files use.
function shape(desc) {
  const e = luna.registry.spawn([]);
  luna.registry.setBlob(e, blob("luna-scene::value"), utf8(JSON.stringify(desc)));
  luna.api(codec).decode({ entity: e, blob: blob("luna-physics-module::shape").id });
  return e;
}

// A rigid body at `at` owning its shape entity.
function body(desc, at, motion_type) {
  const s = shape(desc);
  const e = luna.registry.spawn([
    [Transform, { translation: location(...at) }],
    [RigidBody, { shape: s, motion_type }],
    [Velocity, {}],
  ]);
  luna.registry.attach(s, e);
  return e;
}

const named = {};

// A chain of five links hanging from a hinge in the world.
const links = [-5.3, -4.9, -4.5, -4.1, -3.7].map((x) =>
  body({ kind: "box", half_extents: [0.2, 0.05, 0.05] }, [x, 4.0, 8.0], 2),
);
named.link4 = links[4];
const pivot = location(-5.5, 4.0, 8.0);
const z = [0.0, 0.0, 1.0];
const x = [1.0, 0.0, 0.0];
named.pivot = luna.registry.spawn([
  [PhysicsJoint, { body2: links[0] }],
  [HingeJoint, { point1: pivot, point2: pivot, hinge_axis1: z, hinge_axis2: z, normal_axis1: x, normal_axis2: x }],
]);
for (let i = 1; i < links.length; i++) {
  const at = location(-5.5 + 0.4 * i, 4.0, 8.0);
  luna.registry.spawn([
    [PhysicsJoint, { body1: links[i - 1], body2: links[i] }],
    [PointJoint, { point1: at, point2: at }],
  ]);
}

// A character walking along -Z.
const capsule = shape({ kind: "capsule", half_height: 0.5, radius: 0.3 });
named.walker = luna.registry.spawn([
  [Transform, { translation: location(-3.0, 0.9, 9.5) }],
  [Character, { shape: capsule }],
  [CharacterInput, { velocity: [0.0, 0.0, -0.5] }],
]);
luna.registry.attach(capsule, named.walker);

// Soft bodies, the car and the ragdoll come from the module's presets.
const make = (id, args) => luna.invoke(id, args).entity;
named.cloth = make("physics.soft.create", { preset: "cloth", position: location(-0.5, 3.0, 8.5), size_x: 16, spacing: 0.1 });
named.rope = make("physics.soft.create", { preset: "rope", position: location(-2.6, 3.5, 10.0), segments: 20, length: 1.5 });
named.balloon = make("physics.soft.create", { preset: "sphere", position: location(0.4, 1.0, 10.0), radius: 0.35 });
named.jelly = make("physics.soft.create", { preset: "cube", position: location(-1.6, 1.0, 10.0), grid: 5, spacing: 0.1 });
named.car = make("physics.vehicle.create", { kind: "car", position: location(3.5, 1.0, 10.0) });
luna.registry.insert(named.car, VehicleInput, { forward: 0.3, right: 1.0 });
named.ragdoll = make("physics.ragdoll.create", { position: location(6.5, 0.0, 8.0), rotation: [0.149438, 0.0, 0.0, 0.988771] });

// A kinematic sphere head with hair.
named.head = body({ kind: "sphere", radius: 0.12 }, [1.5, 1.6, 10.5], 1);
luna.registry.insert(named.head, PhysicsHair, { strands: 128, segments: 12, length: 0.25, radius: 0.12 });

return named;
