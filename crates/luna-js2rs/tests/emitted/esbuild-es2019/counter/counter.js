import { capability, channel, component, entity, singleton, system, u32, Status } from "luna";
const Counter = component("example.counter_js::Counter", { value: u32 });
const Scaled = component("example.counter_js::Scaled", { value: u32 });
const Gain = component("example.counter_js::Gain", { value: u32 }, { default: { value: 1 } });
const Stepped = channel("example.counter_js::Stepped", { counter: entity, value: u32 }, { capacity: 1024 });
function load() {
  const input = singleton("example.counter_js");
  system({
    name: "example.counter_js.increment",
    query: { write: [Counter] },
    sends: [Stepped],
    run(chunk) {
      const c = chunk.write(Counter);
      for (let i = 0; i < chunk.len; i++) {
        const v = c.value(i) + 1;
        c.setValue(i, v);
        chunk.send(Stepped, { counter: chunk.entity(i), value: v });
      }
    }
  });
  system({
    name: "example.counter_js.scale",
    stage: "fixed",
    query: { read: [Counter], writeMarked: [Scaled] },
    reads: [Gain],
    run(chunk) {
      var _a, _b;
      const gain = (_b = (_a = chunk.get(input, Gain)) == null ? void 0 : _a.value) != null ? _b : 1;
      const c = chunk.read(Counter), s = chunk.write(Scaled);
      for (let i = 0; i < chunk.len; i++) {
        const v = c.value(i) * gain;
        if (v > 4294967295) throw new RangeError(`counter ${chunk.entity(i)} times ${gain} overflows u32`);
        if (s.value(i) !== v) s.setValue(i, v);
      }
    }
  });
  capability({
    id: "counter_js.spawn",
    effects: "mutating",
    summary: "Spawns `count` counters starting at 0; returns their entities.",
    args: { count: "integer" },
    examples: [{ args: { count: 2 }, note: "spawn two counters" }]
  }, (cx, { count }) => {
    if (!(count >= 1 && count <= 1e4)) throw new Status("INVALID", "`count` must be 1 to 10000");
    const entities = [];
    for (let i = 0; i < count; i++) {
      entities.push(cx.commands.spawn([[Counter, { value: 0 }], [Scaled, { value: 0 }]]));
    }
    return { entities };
  });
  capability({
    id: "counter_js.gain.set",
    effects: "mutating",
    summary: "Sets the gain on the `example.counter_js` singleton that the scale system multiplies by.",
    args: { gain: "integer" },
    examples: [{ args: { gain: 3 }, note: "triple the scaled values" }]
  }, (cx, { gain }) => {
    cx.commands.insert(input, Gain, { value: gain });
    return { gain };
  });
  capability({
    id: "counter_js.gain.get",
    effects: "read_only",
    summary: "Reads the gain on the `example.counter_js` singleton (1 until it is set).",
    examples: [{ args: {}, note: "read the gain" }]
  }, (cx) => {
    var _a, _b;
    return { gain: (_b = (_a = cx.registry.get(input, Gain)) == null ? void 0 : _a.value) != null ? _b : 1 };
  });
}
export {
  Counter,
  Gain,
  Scaled,
  Stepped,
  load
};
//# sourceMappingURL=counter.js.map
