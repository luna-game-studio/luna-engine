// TypeScript enums: one declared in the file that reads it, one it exports, and one imported
// from another file.

import { component, f64, system } from "luna";
import type { Chunk } from "luna";
import { Mode } from "./mode";

export const A = component("t.enums::A", { x: f64 });

enum Local { Idle, Run = 4, Back = -1 }
export enum Dir { Up = 1, Down = -1 }

export function load(): void {
  system({
    name: "t.enums.step",
    stage: "fixed",
    query: { write: [A] },
    run(chunk: Chunk) {
      const a = chunk.write(A);
      for (let i = 0; i < chunk.len; i++) {
        const m = Mode.Run + Local.Back + Dir.Up;
        a.setX(i, a.x(i) + m);
      }
    },
  });
}
