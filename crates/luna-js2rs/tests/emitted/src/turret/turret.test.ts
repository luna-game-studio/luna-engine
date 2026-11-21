// Tests of the example turret script module, run on every backend (and compiled) by
// `luna_script::testing::check_script_module`. Each `test_*` export gets a fresh App with the
// module.

import type { Test } from "luna";
import { Transform } from "luna.scene";
import { Turret } from "game.turret";

export function test_a_turret_with_nothing_in_range_keeps_no_target(t: Test): void {
  const e = t.registry.spawn([[Transform, {}], [Turret, { range: 5 }]]);
  t.fixed(3);
  const s = t.api("game.turret.v1").state({ turret: e });
  t.equal([s.target, s.shots, s.cooldown], [0, 0, 0]);
}

export function test_reload_sets_the_cooldown_that_counts_down(t: Test): void {
  const e = t.registry.spawn([[Transform, {}], [Turret, {}]]);
  t.equal(t.api("game.turret.v1").reload({ turret: e, cooldown: 2 }).shots, 0);
  t.equal(t.api("game.turret.v1").state({ turret: e }).cooldown, 2);
  t.fixed(6);
  const left = t.api("game.turret.v1").state({ turret: e }).cooldown;
  t.assert(left > 1.8 && left < 2, `cooldown ${left}`);
}

export function test_state_of_an_entity_without_a_turret_is_not_found(t: Test): void {
  const e = t.registry.spawn([[Transform, {}]]);
  let status = "";
  try {
    t.api("game.turret.v1").state({ turret: e });
  } catch (err) {
    status = (err as { code: string }).code;
  }
  t.equal(status, "NOT_FOUND");
}
