// A module of two files for a bundler: each declares a `count`, and this one reads the
// other's constant, enum and function.

import { component, f64, system } from "luna";
import type { Chunk } from "luna";
import { LIMIT, Mode, scale } from "./lib/math";

const count = 3;

export const P = component("t.bundle::P", { x: f64, y: f64 });

function clamp(v: number): number {
  return v > LIMIT ? LIMIT : v;
}

export function load(): void {
  system({
    name: "t.bundle.step",
    query: { write: [P] },
    run(chunk: Chunk) {
      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        p.setX(i, clamp(scale(p.x(i)) + count + Mode.Run));
      }
    },
  });
}
