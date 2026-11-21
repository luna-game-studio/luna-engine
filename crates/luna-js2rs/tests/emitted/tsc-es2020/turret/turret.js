// An example script module: turrets that look along +Z from their `Transform` every fixed
// step through `luna.physics`' raycast, send `game.turret::Fired` at the first body in range
// and cool down for a second. It provides `game.turret.v1`, declared below: `state` reads a
// turret from any chunk, `reload` sets its cooldown from exclusive code.
//
// Turrets live in the Registry; the module keeps nothing between calls.
import { api, channel, component, entity, f32, record, system, u32, Status } from "luna";
import { Transform } from "luna.scene";
import { query } from "luna.physics";
export const Turret = component("game.turret::Turret", {
    range: f32, cooldown: f32, target: entity, shots: u32,
}, { default: { range: 20 } });
export const Fired = channel("game.turret::Fired", { turret: entity, target: entity }, { capacity: 256 });
export const TurretRef = record("game.turret.v1::TurretRef", { turret: entity });
export const TurretState = record("game.turret.v1::TurretState", {
    target: entity, shots: u32, cooldown: f32,
});
export const Reload = record("game.turret.v1::Reload", { turret: entity, cooldown: f32 });
export const Shots = record("game.turret.v1::Shots", { shots: u32 });
export const TurretV1 = api("game.turret.v1", { minor: 0 }, {
    state: { since: 0, thread: "chunk", status: ["OK", "NOT_FOUND"], input: TurretRef, output: TurretState },
    reload: { since: 0, thread: "exclusive", status: ["OK", "NOT_FOUND"], input: Reload, output: Shots },
});
/** Seconds between shots. */
const COOLDOWN = 1;
function turret(cx, e) {
    const t = cx.registry.get(e, Turret);
    if (!t)
        throw new Status("NOT_FOUND", `entity ${e} is not a turret`);
    return t;
}
export function load() {
    const physics = api.use(query);
    system({
        name: "game.turret.aim", stage: "fixed", after: ["luna.physics.events"],
        query: { read: [Transform], write: [Turret] }, sends: [Fired],
        run(chunk) {
            const t = chunk.read(Transform), tu = chunk.write(Turret);
            for (let i = 0; i < chunk.len; i++) {
                const cd = tu.cooldown(i);
                if (cd > 0) {
                    tu.setCooldown(i, Math.max(0, cd - chunk.dt));
                    continue;
                }
                const hit = physics.raycast({
                    origin: [t.translation(i, 0), t.translation(i, 1), t.translation(i, 2)],
                    direction: [0, 0, 1], max_distance: tu.range(i),
                });
                tu.setTarget(i, hit.entity);
                if (hit.entity) {
                    chunk.send(Fired, { turret: chunk.entity(i), target: hit.entity });
                    tu.setShots(i, tu.shots(i) + 1);
                    tu.setCooldown(i, COOLDOWN);
                }
            }
        },
    });
    api.provide(TurretV1, {
        state(cx, { turret: e }) {
            const t = turret(cx, e);
            return { target: t.target, shots: t.shots, cooldown: t.cooldown };
        },
        reload(cx, { turret: e, cooldown }) {
            const t = turret(cx, e);
            cx.commands.insert(e, Turret, { ...t, cooldown });
            return { shots: t.shots };
        },
    });
}
//# sourceMappingURL=turret.js.map