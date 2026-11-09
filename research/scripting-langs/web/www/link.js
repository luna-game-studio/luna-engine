// Imported by the engine module: one chunk of a script system (`js_chunk`), the frame number and
// the call-cost probe. The worker installs the implementations on `globalThis`.
export function js_chunk(s, n, p0, p1, p2) {
  return globalThis.__chunk(s, n, p0, p1, p2);
}

export function js_set_frame(f, e) {
  globalThis.__set_frame(f, e);
}

export function js_echo(x) {
  return globalThis.__echo(x);
}
