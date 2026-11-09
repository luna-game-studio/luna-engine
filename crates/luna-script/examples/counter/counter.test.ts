// Tests of the example counter script module, run on every backend by
// `luna_script::testing::check_script_module` and in the browser smoke. Each `test_*` export
// gets a fresh App with the module.

import type { Test } from "luna";
import { Counter, Gain, Scaled, Stepped } from "example.counter_js";

export function test_counters_count_every_frame_and_send(t: Test): void {
  const [a, b] = t.invoke("counter_js.spawn", { count: 2 }).entities;
  const since = t.world.events(Stepped).next;
  t.update(3);
  t.equal(t.world.get(a, Counter)?.value, 3);
  t.equal(t.world.get(b, Counter)?.value, 3);
  t.equal(t.world.events(Stepped, since).len, 6);
}

export function test_the_fixed_step_scales_by_the_gain(t: Test): void {
  const [e] = t.invoke("counter_js.spawn", { count: 1 }).entities;
  t.invoke("counter_js.gain.set", { gain: 5 });
  t.equal(t.invoke("counter_js.gain.get", {}).gain, 5);
  t.update(2);
  t.fixed(1);
  t.equal(t.world.get(e, Scaled)?.value, 10);
  const host = t.world.singleton("example.counter_js");
  t.equal(t.world.get(host, Gain)?.value, 5);
}
