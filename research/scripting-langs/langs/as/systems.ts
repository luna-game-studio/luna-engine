// The large-scale ECS systems in AssemblyScript: `luna_chunk(sys, n, c0, c1, c2)` runs system
// `sys` over `n` rows of raw POD columns at addresses in linear memory (the engine's memory when
// it is shared, else a copy); host functions are imports from `env`.

@external("env", "luna_host_get")
declare function host_get(lo: u32, hi: u32): usize;
@external("env", "luna_host_send")
declare function host_send(lo: u32, hi: u32, amount: f32): void;
@external("env", "luna_host_add")
declare function host_add(a: f64, b: f64): f64;

const DT: f32 = <f32>(1.0 / 60.0);
const STEER_GAIN: f32 = 2.0;
const COHESION: f32 = 0.5;
const BOUND: f32 = 120.0;
const VIEW_R2: f32 = 3600.0;
const ANCHORS = 8;

let frame: u32 = 0;
let every: u32 = 100;
// The anchors' positions, in static memory.
const AX: usize = memory.data(4 * 3 * ANCHORS);

@inline function f(p: usize, i: i32): f32 { return load<f32>(p + (<usize>i << 2)); }
@inline function sf(p: usize, i: i32, v: f32): void { store<f32>(p + (<usize>i << 2), v); }
@inline function u(p: usize, i: i32): u32 { return load<u32>(p + (<usize>i << 2)); }

export function luna_set_frame(fr: u32, e: u32): void {
  frame = fr;
  every = e;
}

export function luna_echo(x: f64): f64 {
  return x + 1.0;
}

export function luna_calls(n: u32): f64 {
  let acc = 0.0;
  for (let i: u32 = 0; i < n; i++) acc = host_add(acc, 1.0);
  return acc;
}

function integrate(n: i32, p: usize, v: usize): void {
  for (let i = 0; i < 3 * n; i++) sf(p, i, f(p, i) + f(v, i) * DT);
}

function steer(n: i32, t: usize, p: usize, v: usize): void {
  for (let i = 0; i < n; i++) {
    const o = host_get(u(t, 2 * i), u(t, 2 * i + 1));
    if (o == 0) continue;
    const dx = f(o, 0) - f(p, 3 * i), dy = f(o, 1) - f(p, 3 * i + 1), dz = f(o, 2) - f(p, 3 * i + 2);
    const s = STEER_GAIN * DT / Mathf.sqrt(dx * dx + dy * dy + dz * dz + 1);
    sf(v, 3 * i, f(v, 3 * i) + dx * s);
    sf(v, 3 * i + 1, f(v, 3 * i + 1) + dy * s);
    sf(v, 3 * i + 2, f(v, 3 * i + 2) + dz * s);
  }
}

function flock(n: i32, p: usize, v: usize): void {
  for (let k = 0; k < ANCHORS; k++) {
    const o = host_get(<u32>k, 1);
    sf(AX, 3 * k, f(o, 0));
    sf(AX, 3 * k + 1, f(o, 1));
    sf(AX, 3 * k + 2, f(o, 2));
  }
  const c = COHESION * DT;
  for (let i = 0; i < n; i++) {
    const x = f(p, 3 * i), y = f(p, 3 * i + 1), z = f(p, 3 * i + 2);
    let best = Infinity as f32;
    let bi = 0;
    for (let k = 0; k < ANCHORS; k++) {
      const dx = f(AX, 3 * k) - x, dy = f(AX, 3 * k + 1) - y, dz = f(AX, 3 * k + 2) - z;
      const d2 = dx * dx + dy * dy + dz * dz;
      if (d2 < best) { best = d2; bi = k; }
    }
    sf(v, 3 * i, f(v, 3 * i) + (f(AX, 3 * bi) - x) * c);
    sf(v, 3 * i + 1, f(v, 3 * i + 1) + (f(AX, 3 * bi + 1) - y) * c);
    sf(v, 3 * i + 2, f(v, 3 * i + 2) + (f(AX, 3 * bi + 2) - z) * c);
  }
}

function bounds(n: i32, p: usize, v: usize): void {
  for (let i = 0; i < 3 * n; i++) {
    const x = f(p, i);
    if (x > BOUND) { sf(p, i, BOUND); sf(v, i, -f(v, i)); }
    else if (x < -BOUND) { sf(p, i, -BOUND); sf(v, i, -f(v, i)); }
  }
}

function cull(n: i32, p: usize, fl: usize): void {
  for (let i = 0; i < n; i++) {
    const x = f(p, 3 * i), y = f(p, 3 * i + 1), z = f(p, 3 * i + 2);
    store<u32>(fl + (<usize>(2 * i) << 2), x * x + y * y + z * z < VIEW_R2 ? 1 : 0);
  }
}

function regen(n: i32, h: usize): void {
  for (let i = 0; i < n; i++) {
    let hp = f(h, 3 * i) + f(h, 3 * i + 2) * DT;
    if (hp < 0) hp = 0;
    const max = f(h, 3 * i + 1);
    if (hp > max) hp = max;
    sf(h, 3 * i, hp);
  }
}

function cooldown(n: i32, c: usize): void {
  for (let i = 0; i < n; i++) {
    let t = f(c, 2 * i) - DT;
    if (t <= 0) t += f(c, 2 * i + 1);
    sf(c, 2 * i, t);
  }
}

function count(n: i32, h: usize, fl: usize): f64 {
  let k = 0;
  for (let i = 0; i < n; i++) {
    if (u(fl, 2 * i) != 0 && f(h, 3 * i) < <f32>0.5 * f(h, 3 * i + 1)) k++;
  }
  return <f64>k;
}

function random(n: i32, t: usize, a: usize): void {
  for (let i = 0; i < n; i++) {
    const o = host_get(u(t, 2 * i), u(t, 2 * i + 1));
    if (o == 0) continue;
    sf(a, 3 * i, f(a, 3 * i) + f(o, 0));
    sf(a, 3 * i + 1, f(a, 3 * i + 1) + f(o, 1));
    sf(a, 3 * i + 2, f(a, 3 * i + 2) + f(o, 2));
  }
}

function send(n: i32, e: usize, h: usize): void {
  for (let i = 0; i < n; i++) {
    const lo = u(e, 2 * i);
    if ((lo + frame) % every == 0) host_send(lo, u(e, 2 * i + 1), f(h, 3 * i));
  }
}

// Event records: entity (two u32s), amount (f32), padding.
function read(n: i32, r: usize): f64 {
  let sum = 0.0;
  for (let i = 0; i < n; i++) sum += <f64>f(r, 4 * i + 2);
  return sum;
}

export function luna_chunk(sys: u32, n: u32, c0: usize, c1: usize, c2: usize): f64 {
  const m = <i32>n;
  switch (sys) {
    case 0: integrate(m, c0, c1); break;
    case 1: steer(m, c0, c1, c2); break;
    case 2: flock(m, c0, c1); break;
    case 3: bounds(m, c0, c1); break;
    case 4: cull(m, c0, c1); break;
    case 5: regen(m, c0); break;
    case 6: cooldown(m, c0); break;
    case 7: return count(m, c0, c1);
    case 8: random(m, c0, c1); break;
    case 9: send(m, c0, c1); break;
    case 10: return read(m, c1);
    default: return NaN;
  }
  return 0;
}
