// The kernel of docs/research/js-jit.md §3.1: a loop over four Float32Array columns, the
// position moved by the velocity times dt and the velocity reversed where the position would
// leave 0 to 100. `setup(rows)`, then `frame()` once a frame; `checksum()` is the FNV-1a hash
// of the columns' bytes (734657d6 for 100,000 rows after 60 frames).
var px, py, vx, vy, rows;
const dt = 1 / 60;

function setup(n) {
  rows = n;
  px = new Float32Array(n); py = new Float32Array(n);
  vx = new Float32Array(n); vy = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    px[i] = (7 * i % 100) + 0.5;
    py[i] = (13 * i % 100) + 0.25;
    vx[i] = ((i % 17) - 8) * 0.75;
    vy[i] = ((i % 23) - 11) * 0.5;
  }
}

function frame() {
  const n = rows;
  for (let i = 0; i < n; i++) {
    const x = px[i] + vx[i] * dt;
    const y = py[i] + vy[i] * dt;
    if (x < 0 || x > 100) vx[i] = -vx[i]; else px[i] = x;
    if (y < 0 || y > 100) vy[i] = -vy[i]; else py[i] = y;
  }
}

function checksum() {
  let h = 0x811c9dc5;
  for (const column of [px, py, vx, vy]) {
    const bytes = new Uint8Array(column.buffer);
    for (let i = 0; i < bytes.length; i++) h = Math.imul(h ^ bytes[i], 16777619) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}
