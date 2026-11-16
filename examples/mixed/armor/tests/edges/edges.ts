// The TypeScript part of `t.edges`. Each probe's `op` picks what its row calls in the Rust
// part, which calls back into what this file exports.

import { api, capability, component, f32, f64, record, Status, system } from "luna";
import type { ApiContext, CapabilityContext, Chunk, Entity } from "luna";
import {
  Probe, bounce, bounce_pad, checked, ended, guarded, labelled, native_only, owned, registered, retried, widest, zoom,
} from "t.edges/rust";

/** A component of the TypeScript part that the Rust part registers first. */
export const Mark = component("t.edges::Mark", { v: f32, w: f32 });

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

/** `k` script calls deep, then the Rust part's `bounce_pad`, which calls `padded` back. */
function pad(k: number, n: number, k0: number): number {
  if (k <= 0) return bounce_pad(n, k0);
  return pad(k - 1, n, k0) + 0;
}

/** `n` levels through the Rust part, each `k` script calls deep. */
export function padded(n: number, k: number): number {
  if (n <= 0) return 0;
  return pad(k, n - 1, k) + 1;
}

/** Throws a status of its own reason. */
export function refuses(x: number): number {
  if (x < 0) throw new Status("INVALID", "the script's own reason");
  return x;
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
        else if (op === 8) retried(x);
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

  capability({
    id: "edges.padded.get", effects: "read_only", summary: "How deep `n` levels of `k` script calls go.",
    args: { n: "number", k: "number" },
  }, (cx: CapabilityContext, { n, k }: { n: number; k: number }) => ({ depth: padded(n, k) }));

  capability({
    id: "edges.user.check", effects: "read_only", summary: "Calls into `t.user`, which calls the Rust table.",
    args: { x: "number" },
  }, (cx: CapabilityContext, { x }: { x: number }) => cx.invoke("user.api.get", { x }));

  capability({
    id: "edges.half.check", effects: "read_only", summary: "Calls into `t.user`, which calls the TypeScript table.",
    args: { x: "number" },
  }, (cx: CapabilityContext, { x }: { x: number }) => cx.invoke("user.half.get", { x }));

  api.provide(EdgesTsV1, {
    half(cx: ApiContext, { x }: { x: number }) {
      return { x: x / 2 };
    },
  });

  capability({
    id: "edges.native.get", effects: "read_only", summary: "The Rust part's native-only function.",
    args: { x: "number" },
  }, (cx: CapabilityContext, { x }: { x: number }) => ({ y: native_only(x) }));
}

const X = record("t.edges.ts.v1::X", { x: f64 });

/** The TypeScript part's table. */
const EdgesTsV1 = api("t.edges.ts.v1", { minor: 0 }, {
  half: { since: 0, thread: "exclusive", status: ["OK"], input: X, output: X },
});
