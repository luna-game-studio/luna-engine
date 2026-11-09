// Runs `luna.math` over the inputs of the cross-engine study of `Math` (100,000 per operation,
// spread as there) and a list of special values, writing `[x, y, result]` per input as f64s to
// the blob `test.mathbits::results` on the `test.mathbits` singleton. Inputs are made with
// arithmetic only, so every engine makes the same ones.

import { blob, capability, math, singleton, Status } from "luna";

const N = 100000;
// Arguments spread over [-600, 770] for periodic and odd functions, (0, 1370] for the others.
const any = (i: number) => i * 0.0137 - 600;
const pos = (i: number) => i * 0.0137 + 0.001;
const unit = (i: number) => i / 50000 - 1;
const near = (i: number) => i * 0.0014 - 70;
const wide = (i: number) => i * 0.016 - 800;
// 2^k by doubling, exact everywhere.
const P2: number[] = [1];
for (let k = 1; k < 1024; k++) P2.push(P2[k - 1] * 2);
// From 2^21 to 2^1023: the large-argument reduction of sin, cos and tan.
const big = (i: number) => (1 + (i % 1000) / 1000) * P2[21 + ((i / 100) | 0) % 1002];

const SPECIAL = [
  0, -0, 1, -1, 0.5, -0.5, 2, -2, 8, 27, -27, 64, 1000, 0.125, 0.75, -0.75, 3, 10, 100,
  3.141592653589793, -3.141592653589793, 1.5707963267948966, 4.71238898038469, 6.283185307179586,
  0.7853981633974483, 2.356194490192345, 1e-300, 1e-310, 5e-324, -5e-324, 2.2250738585072014e-308,
  1e-20, -1e-20, 1e-8, 1e22, 1e300, -1e300, 1.7976931348623157e308, -1.7976931348623157e308,
  709.782712893383, 710, -745.1332191019411, -746, 700, -700, 20, -20, 22, 56, 0.25, -0.25,
  Infinity, -Infinity, NaN,
];

type Op = [(i: number) => number, ((i: number) => number) | null, (x: number, y: number) => number];

const OPS: Record<string, Op> = {
  sin: [any, null, math.sin],
  cos: [any, null, math.cos],
  tan: [any, null, math.tan],
  sin_big: [big, null, math.sin],
  cos_big: [big, null, math.cos],
  tan_big: [big, null, math.tan],
  asin: [unit, null, math.asin],
  acos: [unit, null, math.acos],
  atan: [any, null, math.atan],
  atan2: [any, () => 0.7, math.atan2],
  atan2_y: [(i) => (i % 400) - 200.5, (i) => i * 0.003 - 150, math.atan2],
  exp: [near, null, math.exp],
  exp_wide: [wide, null, math.exp],
  expm1: [near, null, math.expm1],
  expm1_wide: [wide, null, math.expm1],
  log: [pos, null, math.log],
  log1p: [(i) => i * 0.0137 - 0.999, null, math.log1p],
  log2: [pos, null, math.log2],
  log10: [pos, null, math.log10],
  pow: [pos, () => 1.37, math.pow],
  pow_wide: [(i) => i * 0.0000137 + 0.3, (i) => i * 0.0071 - 355, math.pow],
  pow_int: [(i) => (i % 2000) * 0.37 - 370, (i) => (i % 31) - 15, math.pow],
  cbrt: [any, null, math.cbrt],
  hypot: [any, () => 2.5, math.hypot],
  sinh: [near, null, math.sinh],
  cosh: [near, null, math.cosh],
  tanh: [any, null, math.tanh],
  asinh: [any, null, math.asinh],
  acosh: [(i) => i * 0.0137 + 1, null, math.acosh],
  atanh: [unit, null, math.atanh],
};

const ENGINE: Record<string, (x: number) => number> = { sin: Math.sin };

export function load(): void {
  const results = blob("test.mathbits::results");
  const host = singleton("test.mathbits");

  capability({
    id: "mathbits.run", effects: "mutating",
    summary: "Runs one operation over its inputs into the results blob.",
    args: { op: "string" },
  }, (cx, { op }: { op: string }) => {
    const found = OPS[op];
    if (!found) throw new Status("NOT_FOUND", `no operation \`${op}\``);
    const [xf, yf, f] = found;
    const out = new Float64Array(3 * (N + SPECIAL.length));
    for (let i = 0; i < N + SPECIAL.length; i++) {
      const x = i < N ? xf(i) : SPECIAL[i - N];
      const y = yf === null ? 0 : yf(i % N);
      out[3 * i] = x;
      out[3 * i + 1] = y;
      out[3 * i + 2] = yf === null ? f(x, 0) : f(x, y);
    }
    cx.commands.setBlob(host, results, out);
    return { count: N + SPECIAL.length };
  });

  // Runs `op` over its 100,000 inputs `reps` times with `luna.math` or the engine's `Math`;
  // returns the sum, so the work is not optimized away.
  capability({
    id: "mathbits.time", effects: "read_only",
    summary: "Runs one operation of luna.math or the engine's Math over its inputs.",
    args: { op: "string", engine: "boolean", reps: "integer" },
  }, (_cx, { op, engine, reps }: { op: string; engine: boolean; reps: number }) => {
    const [xf] = OPS[op];
    const f = engine ? ENGINE[op] : OPS[op][2];
    const xs = new Float64Array(N);
    for (let i = 0; i < N; i++) xs[i] = xf(i);
    let sum = 0;
    for (let r = 0; r < reps; r++) {
      for (let i = 0; i < N; i++) sum += f(xs[i], 0);
    }
    return { sum };
  });
}
