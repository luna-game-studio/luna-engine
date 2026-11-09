// A script module in the shape the scripting design proposes: a data contract, a system with a
// chunk callback, an API table and a capability. Used only to time and size TypeScript type
// stripping; it is never run. It uses only erasable syntax (no enums, namespaces or parameter
// properties), which a type stripper can remove without rewriting the code.
import { api, capability, channel, component, entity, f32, system, u32 } from "luna";
import type { Chunk, Entity, Vec3 } from "luna";
import { Transform } from "luna.scene";
import { query } from "luna.physics.query.v1";

interface TurretSettings {
  range: number;
  cooldown: number;
  burst?: number;
}

type FireInput = { turret: Entity };

const Mode = { Idle: 0, Tracking: 1, Firing: 2 } as const;

const DEFAULTS: TurretSettings = { range: 20, cooldown: 1, burst: 3 };

export const Turret = component("game.turret::Turret", {
  range: f32,
  cooldown: f32,
  target: entity,
  mode: u32,
  shots: u32,
}, { default: { range: DEFAULTS.range } });

export const Fired = channel("game.turret::Fired", { turret: entity, target: entity }, {
  capacity: 256,
});

const physics = api.use(query, 0);

function forward(t: ReturnType<Chunk["read"]>, i: number): Vec3 {
  const x = t.rotationX(i) as number;
  const y = t.rotationY(i) as number;
  const z = t.rotationZ(i) as number;
  const w = t.rotationW(i) as number;
  return [2 * (x * z + w * y), 2 * (y * z - w * x), 1 - 2 * (x * x + y * y)];
}

function cool(value: number, dt: number): number {
  return value > dt ? value - dt : 0;
}

class Burst<T extends { shots: number }> {
  private left: number;
  private readonly owner: T;
  constructor(limit: number, owner: T) {
    this.left = limit;
    this.owner = owner;
  }
  next(): boolean {
    if (this.left <= 0) return false;
    this.left -= 1;
    this.owner.shots += 1;
    return true;
  }
}

export function load(): void {
  system({
    name: "game.turret.aim",
    stage: "fixed",
    after: ["luna.physics.events"],
    query: { read: [Transform], write: [Turret] },
    sends: [Fired],
    uses: [physics],
    parallel: true,
    run(chunk: Chunk): void {
      const t = chunk.read(Transform);
      const tu = chunk.write(Turret);
      for (let i = 0; i < chunk.len; i++) {
        const left = cool(tu.cooldown(i), chunk.dt);
        if (left > 0) {
          tu.setCooldown(i, left);
          continue;
        }
        const hit = physics.raycast(chunk, {
          origin: [t.translationX(i), t.translationY(i), t.translationZ(i)] as Vec3,
          dir: forward(t, i),
          len: tu.range(i),
        });
        if (hit.entity !== 0) {
          chunk.send(Fired, { turret: chunk.entity(i), target: hit.entity });
          tu.setTarget(i, hit.entity);
          tu.setMode(i, Mode.Firing);
          tu.setCooldown(i, DEFAULTS.cooldown);
        } else {
          tu.setMode(i, Mode.Tracking);
        }
      }
    },
  });

  api.provide("game.turret.v1", {
    fire: { thread: "exclusive", input: { turret: entity }, output: {} },
  }, {
    fire(cx, input: FireInput): number {
      const shots = { shots: 0 };
      const burst = new Burst(DEFAULTS.burst ?? 1, shots);
      while (burst.next()) {
        cx.commands.send(Fired, { turret: input.turret, target: 0 });
      }
      return shots.shots;
    },
  });

  capability(
    { id: "turret.fire", effects: "mutating", args: { turret: "entity" } },
    (_cx, args: { turret: Entity }) => api.call("game.turret.v1", "fire", { turret: args.turret }),
  );
}
