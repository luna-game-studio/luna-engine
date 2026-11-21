// Tests of the example counter script module, run on every backend by
// `luna_script::testing::check_script_module` and in the browser smoke. Each `test_*` export
// gets a fresh App with the module.
import { Counter, Gain, Scaled, Stepped } from "example.counter_js";
export function test_counters_count_every_frame_and_send(t) {
    var _a, _b;
    const [a, b] = t.invoke("counter_js.spawn", { count: 2 }).entities;
    const since = t.registry.events(Stepped).next;
    t.update(3);
    t.equal((_a = t.registry.get(a, Counter)) === null || _a === void 0 ? void 0 : _a.value, 3);
    t.equal((_b = t.registry.get(b, Counter)) === null || _b === void 0 ? void 0 : _b.value, 3);
    t.equal(t.registry.events(Stepped, since).len, 6);
}
export function test_the_fixed_step_scales_by_the_gain(t) {
    var _a, _b;
    const [e] = t.invoke("counter_js.spawn", { count: 1 }).entities;
    t.invoke("counter_js.gain.set", { gain: 5 });
    t.equal(t.invoke("counter_js.gain.get", {}).gain, 5);
    t.update(2);
    t.fixed(1);
    t.equal((_a = t.registry.get(e, Scaled)) === null || _a === void 0 ? void 0 : _a.value, 10);
    const host = t.registry.singleton("example.counter_js");
    t.equal((_b = t.registry.get(host, Gain)) === null || _b === void 0 ? void 0 : _b.value, 5);
}
//# sourceMappingURL=counter.test.js.map