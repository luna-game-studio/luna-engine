// The example turret script module in the sketch (today: crates/luna-script/examples/turret).
import { module, chunkEntry, exclusiveEntry, entity, f32, u32, Status } from "luna";
import type { ChunkEntryContext, Entity } from "luna";
import { Transform } from "luna.scene";
import { query } from "luna.physics";

const m = module("game.turret");

/** A turret: looks along +Z for a body in `range`, fires at it and cools down for a second. */
export const Turret = m.component("Turret", {
  range: f32, cooldown: f32, target: entity, shots: u32,
}, { default: { range: 20 } });

/** Sent when a turret fires at the first body in range. */
export const Fired = m.channel("Fired", { turret: entity, target: entity }, { capacity: 256 });

/** Seconds between shots. */
const COOLDOWN = 1;
const physics = m.use(query);

m.system("aim").fixed().after("luna.physics.events").read(Transform).write(Turret).each((t, tu, it) => {
  if (tu.cooldown > 0) {
    tu.cooldown = Math.max(0, tu.cooldown - it.dt);
    return;
  }
  const hit = physics.raycast({
    origin: [t.translation[0], t.translation[1], t.translation[2]],
    direction: [0, 0, 1], max_distance: tu.range,
  });
  tu.target = hit.entity;
  if (hit.entity) {
    it.send(Fired, { turret: it.entity, target: hit.entity });
    tu.shots += 1;
    tu.cooldown = COOLDOWN;
  }
});

function turret(cx: ChunkEntryContext, e: Entity) {
  const t = cx.world.get(e, Turret);
  if (!t) throw new Status("NOT_FOUND", `entity ${e} is not a turret`);
  return t;
}

m.provide("game.turret.v1", {
  /** The turret's last target (0 for none), the shots it fired and the seconds until it fires again. */
  state: chunkEntry({ turret: entity }, { target: entity, shots: u32, cooldown: f32 },
    (cx, { turret: e }) => {
      const t = turret(cx, e);
      return { target: t.target, shots: t.shots, cooldown: t.cooldown };
    }, { status: ["NOT_FOUND"] }),
  /** Sets the seconds until the turret fires again, when the call returns; returns its shots. */
  reload: exclusiveEntry({ turret: entity, cooldown: f32 }, { shots: u32 },
    (cx, { turret: e, cooldown }) => {
      const t = turret(cx, e);
      cx.commands.insert(e, Turret, { ...t, cooldown });
      return { shots: t.shots };
    }, { status: ["NOT_FOUND"] }),
});
