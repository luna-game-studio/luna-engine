// The raw object luna's runtime (`crates/luna-script/src/runtime/luna.js`, evaluated unchanged)
// takes from `globalThis.__luna_raw`. Registration is kept in JavaScript: components and
// channels resolve to the harness World's ids by name (`__host_id`), systems are collected in
// `__systems` for the harness to build queries from. The calls a chunk makes are the harness's
// native functions, as in luna's script host: `read_component`, `read_events`, `events_send`.
(() => {
  const statuses = { OK: 0, INVALID: -1, NOT_FOUND: -2, WRONG_PHASE: -3, DENIED: -4, CONFLICT: -5,
    LIMIT: -6, FAILED: -7, PANIC: -8 };
  const id = globalThis.__host_id;
  const systems = [];
  const runs = [];
  globalThis.__runs = runs;
  let error = "";
  globalThis.__systems = systems;
  globalThis.__luna_raw = {
    statuses,
    error() { const e = error; error = ""; return e; },
    log() {},
    violation(why) { error = why; },
    register_component(json) { return id(JSON.parse(json).name); },
    register_channel(json) { return id(JSON.parse(json).record.name); },
    register_system(json, index) { systems[index] = JSON.parse(json); return 0; },
    on_system(index, run) { runs[index] = run; },
    read_component: globalThis.__host_get,
    read_events: globalThis.__host_events,
    events_send: globalThis.__host_send,
  };
  delete globalThis.__host_id;
  delete globalThis.__host_get;
  delete globalThis.__host_events;
  delete globalThis.__host_send;
})();
