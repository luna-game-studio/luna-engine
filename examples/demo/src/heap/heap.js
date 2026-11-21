import { capability, component, f32, symbol, system } from "luna";
const Body = component("heap::Body", { x: f32, v: f32, hits: f32 });
let frames = 0;

function depth(n) {
  return n <= 0 ? 0 : 1 + deeper(n - 1);
}

function deeper(n) {
  return n <= 0 ? 0 : 1 + depth(n - 1);
}

export function load() {
  capability({ id: "heap.depth", effects: "read_only", summary: "Counts recursive calls.",
    args: { n: "integer" } }, (cx, { n }) => {
    const result = depth(n);
    // Exercise the helper's checked entry from the browser's JavaScript engine.
    void n;
    return { depth: result };
  });
  const scale = 0.5, tag = symbol("heap.tag");
  system({ name: "heap.step", query: { write: [Body] }, run(chunk) {
    frames++;
    const b = chunk.write(Body);
    const buckets = new Map();
    const fast = [];
    for (let i = 0; i < chunk.len; i++) {
      const s = { x: b.x(i), v: b.v(i) };
      s.x = Math.fround(s.x + s.v * scale);
      const k = Math.floor(s.x) % 8;
      const m = buckets.get(k) ?? { n: 0, sum: 0 };
      buckets.set(k, m);
      m.n++;
      m.sum += s.x;
      if (s.v > 1) fast.push(s.v);
      let h = b.hits(i);
      try {
        if (s.x > 50) throw new RangeError("far");
        h += 1;
      } catch {
        s.x -= 100;
      } finally {
        h += frames % 3;
      }
      b.setX(i, s.x);
      b.setHits(i, h + tag % 2);
    }
    let total = 0;
    for (const [k, m] of buckets) total += k * m.n + m.sum;
    for (const v of fast) total += v * 0.001;
    for (let i = 0; i < chunk.len; i++) b.setHits(i, (b.hits(i) + total) % 1000);
  }});
}
