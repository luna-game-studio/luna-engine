// The suite in JavaScript, for QuickJS, Boa, V8 and the browser. `pos` and `vel` are
// Float32Arrays the host binds once; `pb` and `vb` are the chunk's first float in each (0 when
// the host copies the chunk into its own buffers, an offset into wasm memory in the browser).

let pos = new Float32Array(0);
let vel = new Float32Array(0);

function set_cols(p, v) {
  pos = p instanceof Float32Array ? p : new Float32Array(p);
  vel = v instanceof Float32Array ? v : new Float32Array(v);
}

function integrate(n, dt, pb, vb) {
  const p = pos, v = vel;
  pb = pb | 0;
  vb = vb | 0;
  for (let i = 0; i < n; i++) {
    const a = pb + 3 * i, b = vb + 3 * i;
    p[a] += v[b] * dt;
    p[a + 1] += v[b + 1] * dt;
    p[a + 2] += v[b + 2] * dt;
  }
}

function mandel(w, h, maxit) {
  let count = 0;
  for (let py = 0; py < h; py++) {
    const y0 = py / h * 3.0 - 1.5;
    for (let px = 0; px < w; px++) {
      const x0 = px / w * 3.5 - 2.5;
      let x = 0.0, y = 0.0, i = 0;
      while (i < maxit && x * x + y * y <= 4.0) {
        const xt = x * x - y * y + x0;
        y = 2.0 * x * y + y0;
        x = xt;
        i++;
      }
      count += i;
    }
  }
  return count;
}

function host_loop(n) {
  const add = host_add;
  let s = 0;
  for (let i = 0; i < n; i++) s = add(s, 1);
  return s;
}

function cb(x) {
  return x + 1;
}

const live = new Array(50000).fill(null);

function gc_frame(f) {
  const k = 20000, l = 50000;
  for (let i = 0; i < k; i++) {
    live[(f * k + i) % l] = { x: i, y: f, z: i * 0.5 };
  }
  let sum = 0.0;
  for (let j = 0; j < 1000; j++) {
    const r = live[j * 50];
    if (r !== null) sum += r.x + r.y;
  }
  return sum;
}
