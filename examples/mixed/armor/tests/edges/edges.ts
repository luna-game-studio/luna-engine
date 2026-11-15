// The TypeScript part of `t.edges`. Each probe's `op` picks what its row calls in the Rust
// part, which calls back into what this file exports.

import { capability, system } from "luna";
import type { CapabilityContext, Chunk, Entity } from "luna";
import { Probe, bounce, checked, ended, guarded, labelled, owned, registered, widest, zoom } from "t.edges/rust";

/** `n` calls deep through the Rust part's `bounce`, which calls it back. */
export function deep(n: number): number {
  if (n <= 0) return 0;
  return bounce(n - 1) + 1;
}

/** `x`; a negative `x` throws. */
export function strict(x: number): number {
  if (x < 0) throw new RangeError("negative");
  return x;
}

/** `x`, and past 1 not the number its annotation says. */
export function label(x: number): number {
  if (x > 1) return "all" as any;
  return x;
}

/** `x` when it is positive; otherwise it ends without returning. */
export function partial(x: number): number {
  if (x > 0) return x;
}

/** The entity whose bits are `x`. */
export function owner(x: number): Entity {
  return x as Entity;
}

/** Twice `host`, a parameter named as the Rust part's handle of the call is not. */
export function twice(host: number): number {
  return host * 2;
}

export function load(): void {
  system({
    name: "t.edges.probe",
    query: { read: [Probe] },
    run(chunk: Chunk) {
      const probe = chunk.read(Probe);
      for (let i = 0; i < chunk.len; i++) {
        const op = probe.op(i), x = probe.x(i);
        if (op === 1) checked(x);
        else if (op === 2) guarded(x);
        else if (op === 3) labelled(x);
        else if (op === 4) ended(x);
        else if (op === 5) deep(x);
        else if (op === 6) owned(x);
        else if (op === 7) throw new RangeError("too much");
      }
    },
  });

  capability({
    id: "edges.deep.get", effects: "read_only", summary: "How deep `n` calls through the Rust part go.",
    args: { n: "number" },
  }, (cx: CapabilityContext, { n }: { n: number }) => ({ depth: deep(n) }));

  capability({
    id: "edges.zoom.get", effects: "read_only", summary: "The Rust part's `zoom` of `v`.",
    args: { v: "number" },
  }, (cx: CapabilityContext, { v }: { v: number }) => ({ z: zoom(v, 1, 2) + registered(1) }));

  capability({
    id: "edges.wide.get", effects: "read_only", summary: "A record with a 64-bit field through the Rust part.",
    args: { big: "number" },
  }, (cx: CapabilityContext, { big }: { big: number }) => ({ big: widest({ big }) }));

  capability({
    id: "edges.caller.check", effects: "read_only", summary: "Calls into `t.caller`, which calls back.",
  }, (cx: CapabilityContext) => cx.invoke("caller.edges.check"));
}
