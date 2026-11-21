// Optional chaining and nullish coalescing, which tools write out for targets below ES2020.

import { component, f64, singleton, system, u32 } from "luna";
import type { Chunk } from "luna";

const P = component("t.ops::P", { x: f64, y: f64 });
const G = component("t.ops::G", { value: u32 });

export function load(): void {
  const input = singleton("t.ops");
  system({
    name: "t.ops.step",
    query: { write: [P] },
    reads: [G],
    run(chunk: Chunk) {
      const p = chunk.write(P);
      const gain = chunk.get(input, G)?.value ?? 1;
      const g = chunk.get(input, G);
      const v = g?.value;
      const w = v ?? 2;
      for (let i = 0; i < chunk.len; i++) p.setX(i, p.x(i) * gain + w);
    },
  });
}
