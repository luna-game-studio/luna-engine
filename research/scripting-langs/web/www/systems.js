// The large-scale ECS systems in JavaScript, for V8, QuickJS-NG and the browser. The host calls
// `run(sys, n, a, ao, b, bo, c, co)` once per chunk: each term is a typed array and the index of
// the chunk's first element in it (0 natively, where each column is its own view; an offset into
// the engine's memory in the browser). Host functions: `host_get(lo, hi)` puts the entity's Pos
// in `SCR` and returns its index there (-1 if missing); `host_send`, `host_spawn`, `host_despawn`
// record commands. Entities are two u32s, low then high.

const DT = Math.fround(1 / 60);
const STEER_GAIN = 2, COHESION = 0.5, BOUND = 120, VIEW_R2 = 3600, ANCHORS = 8;
let frame = 0, every = 100;
let SCR = new Float32Array(3);
const AX = new Float32Array(3 * ANCHORS);

function set_frame(f, e) { frame = f; every = e; }
function set_scratch(v) { SCR = v; }

function integrate(n, p, po, v, vo) {
  for (let i = 0; i < n; i++) {
    const a = po + 3 * i, b = vo + 3 * i;
    p[a] += v[b] * DT;
    p[a + 1] += v[b + 1] * DT;
    p[a + 2] += v[b + 2] * DT;
  }
  return 0;
}

function steer(n, t, to, p, po, v, vo) {
  const k = Math.fround(STEER_GAIN * DT);
  for (let i = 0; i < n; i++) {
    const o = host_get(t[to + 2 * i], t[to + 2 * i + 1]);
    if (o < 0) continue;
    const a = po + 3 * i, b = vo + 3 * i;
    const dx = SCR[o] - p[a], dy = SCR[o + 1] - p[a + 1], dz = SCR[o + 2] - p[a + 2];
    const s = k / Math.sqrt(dx * dx + dy * dy + dz * dz + 1);
    v[b] += dx * s;
    v[b + 1] += dy * s;
    v[b + 2] += dz * s;
  }
  return 0;
}

function flock(n, p, po, v, vo) {
  for (let k = 0; k < ANCHORS; k++) {
    const o = host_get(k, 1);
    AX[3 * k] = SCR[o]; AX[3 * k + 1] = SCR[o + 1]; AX[3 * k + 2] = SCR[o + 2];
  }
  const c = Math.fround(COHESION * DT);
  for (let i = 0; i < n; i++) {
    const a = po + 3 * i, b = vo + 3 * i;
    const x = p[a], y = p[a + 1], z = p[a + 2];
    let best = Infinity, bi = 0;
    for (let k = 0; k < ANCHORS; k++) {
      const dx = AX[3 * k] - x, dy = AX[3 * k + 1] - y, dz = AX[3 * k + 2] - z;
      const d2 = dx * dx + dy * dy + dz * dz;
      if (d2 < best) { best = d2; bi = k; }
    }
    v[b] += (AX[3 * bi] - x) * c;
    v[b + 1] += (AX[3 * bi + 1] - y) * c;
    v[b + 2] += (AX[3 * bi + 2] - z) * c;
  }
  return 0;
}

function bounds(n, p, po, v, vo) {
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < 3; j++) {
      const a = po + 3 * i + j, b = vo + 3 * i + j;
      const x = p[a];
      if (x > BOUND) { p[a] = BOUND; v[b] = -v[b]; }
      else if (x < -BOUND) { p[a] = -BOUND; v[b] = -v[b]; }
    }
  }
  return 0;
}

function cull(n, p, po, f, fo) {
  for (let i = 0; i < n; i++) {
    const a = po + 3 * i;
    const x = p[a], y = p[a + 1], z = p[a + 2];
    f[fo + 2 * i] = x * x + y * y + z * z < VIEW_R2 ? 1 : 0;
  }
  return 0;
}

function regen(n, h, ho) {
  for (let i = 0; i < n; i++) {
    const a = ho + 3 * i;
    const hp = h[a] + h[a + 2] * DT;
    h[a] = hp < 0 ? 0 : hp > h[a + 1] ? h[a + 1] : hp;
  }
  return 0;
}

function cooldown(n, c, co) {
  for (let i = 0; i < n; i++) {
    const a = co + 2 * i;
    let t = c[a] - DT;
    if (t <= 0) t += c[a + 1];
    c[a] = t;
  }
  return 0;
}

function count(n, h, ho, f, fo) {
  let k = 0;
  for (let i = 0; i < n; i++) {
    if (f[fo + 2 * i] !== 0 && h[ho + 3 * i] < 0.5 * h[ho + 3 * i + 1]) k++;
  }
  return k;
}

function random(n, t, to, a, ao) {
  for (let i = 0; i < n; i++) {
    const o = host_get(t[to + 2 * i], t[to + 2 * i + 1]);
    if (o < 0) continue;
    const b = ao + 3 * i;
    a[b] += SCR[o];
    a[b + 1] += SCR[o + 1];
    a[b + 2] += SCR[o + 2];
  }
  return 0;
}

function send(n, e, eo, h, ho) {
  for (let i = 0; i < n; i++) {
    const lo = e[eo + 2 * i];
    if ((lo + frame) % every === 0) host_send(lo, e[eo + 2 * i + 1], h[ho + 3 * i]);
  }
  return 0;
}

// Event records: entity (two u32s), amount (f32), padding; `r` and `f` view the same bytes.
function read(n, r, ro, f, fo) {
  let sum = 0;
  for (let i = 0; i < n; i++) sum += f[fo + 4 * i + 2];
  return sum;
}

function churn(n, e, eo, p, po, v, vo) {
  for (let i = 0; i < n; i++) {
    const lo = e[eo + 2 * i];
    if ((lo + frame) % every === 0) {
      host_despawn(lo, e[eo + 2 * i + 1]);
      const a = po + 3 * i, b = vo + 3 * i;
      host_spawn(p[a] + 1, p[a + 1] + 1, p[a + 2] + 1, v[b], v[b + 1], v[b + 2]);
    }
  }
  return 0;
}

const SYSTEMS = [integrate, steer, flock, bounds, cull, regen, cooldown, count, random, send, read, churn];

function run(s, n, a, ao, b, bo, c, co) {
  return SYSTEMS[s](n, a, ao, b, bo, c, co);
}
