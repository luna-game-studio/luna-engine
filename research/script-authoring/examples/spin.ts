// The guide's spin script module in the sketch (today: crates/luna-script/examples/guide).
import { module, f32 } from "luna";
import { Transform } from "luna.scene";

const m = module("game.spin");

/**
 * Radians per second about the entity's Y axis.
 * @example Spin an entity half a turn per second
 * import { Transform } from "luna.scene";
 * import { Spin } from "game.spin";
 * return luna.world.spawn([[Transform, {}], [Spin, { speed: Math.PI }]]);
 */
export const Spin = m.component("Spin", { speed: f32 });

m.system("rotate").fixed().labels("game.spin.rotate").parallel()
  .read(Spin).writeMarked(Transform).each((s, t, it) => {
    // A row whose fields are not set stays unmarked, so a spin of 0 wakes no change log.
    if (s.speed === 0) return;
    const half = s.speed * it.dt * 0.5, sin = Math.sin(half), cos = Math.cos(half);
    const x = t.rotation[0], y = t.rotation[1], z = t.rotation[2], w = t.rotation[3];
    t.rotation[0] = x * cos - z * sin;
    t.rotation[1] = y * cos + w * sin;
    t.rotation[2] = z * cos + x * sin;
    t.rotation[3] = w * cos - y * sin;
  });
