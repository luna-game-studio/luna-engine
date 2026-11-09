// Imported by the engine module (`guest_cb`): forwards to the callback the harness installs, so
// the engine calls a script or guest function with plain numbers.
export function guest_cb(x) {
  return globalThis.__guest_cb(x);
}
