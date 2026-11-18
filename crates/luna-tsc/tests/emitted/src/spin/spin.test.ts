// Tests of the example spin script module, run on every backend by
// `luna_script::testing::check_script_module`. Each `test_*` export gets a fresh App with the
// module.

import type { Test } from "luna";
import { Transform } from "luna.scene";
import { Spin } from "game.spin";

export function test_a_half_turn_per_second_turns_half_way_in_a_second(t: Test): void {
  const e = t.registry.spawn([[Transform, {}], [Spin, { speed: Math.PI }]]);
  t.fixed(60);
  const [x, y, z, w] = t.registry.get(e, Transform)!.rotation;
  t.assert(Math.abs(x) + Math.abs(z) + Math.abs(w) < 1e-4 && Math.abs(Math.abs(y) - 1) < 1e-4,
    `rotation ${[x, y, z, w]}`);
}

export function test_an_entity_without_speed_keeps_its_rotation(t: Test): void {
  const e = t.registry.spawn([[Transform, {}], [Spin, { speed: 0 }]]);
  t.fixed(10);
  t.equal(t.registry.get(e, Transform)!.rotation, [0, 0, 0, 1]);
}
