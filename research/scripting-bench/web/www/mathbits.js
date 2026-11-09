// Do JS engines agree bit for bit? For each operation, 100,000 results are hashed (FNV-1a over
// the two 32-bit halves of each f64) in 100 blocks of 1,000. Two engines agree on an operation
// when every block hash matches. `mathbits()` returns the JSON text
// {op: {all: hash, blocks: [hash, ...]}}.
function mathbits() {
  const f64 = new Float64Array(1);
  const u32 = new Uint32Array(f64.buffer);
  // Arguments spread over [-600, 770] for periodic and odd functions, (0, 1370] for the others.
  const any = (i) => i * 0.0137 - 600;
  const pos = (i) => i * 0.0137 + 0.001;
  const unit = (i) => (i / 50000) - 1;
  const ops = {
    arith: [any, (x) => (x * 1.0001 + 0.5) / 3.3 - x * x],
    sqrt: [pos, Math.sqrt],
    fround: [any, (x) => Math.fround(x * 1.1)],
    sin: [any, Math.sin],
    cos: [any, Math.cos],
    tan: [any, Math.tan],
    asin: [unit, Math.asin],
    atan: [any, Math.atan],
    atan2: [any, (x) => Math.atan2(x, 0.7)],
    exp: [(i) => i * 0.0014 - 70, Math.exp],
    log: [pos, Math.log],
    pow: [pos, (x) => Math.pow(x, 1.37)],
    cbrt: [any, Math.cbrt],
    hypot: [any, (x) => Math.hypot(x, 2.5)],
    sinh: [(i) => i * 0.0014 - 70, Math.sinh],
    tanh: [any, Math.tanh],
    log2: [pos, Math.log2],
    expm1: [(i) => i * 0.0014 - 70, Math.expm1],
  };
  const out = {};
  for (const name in ops) {
    const [arg, f] = ops[name];
    let all = 0x811c9dc5;
    const blocks = [];
    let h = 0x811c9dc5;
    for (let i = 0; i < 100000; i++) {
      f64[0] = f(arg(i));
      h = Math.imul(h ^ u32[0], 16777619) >>> 0;
      h = Math.imul(h ^ u32[1], 16777619) >>> 0;
      all = Math.imul(all ^ h, 16777619) >>> 0;
      if (i % 1000 === 999) {
        blocks.push(h.toString(16));
        h = 0x811c9dc5;
      }
    }
    out[name] = { all: all.toString(16), blocks };
  }
  return JSON.stringify(out);
}
