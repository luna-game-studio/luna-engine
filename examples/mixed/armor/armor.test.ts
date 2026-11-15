// Tests of the armor module, run in both forms by `luna_script::testing::check_mixed_module`
// and in the browser smoke. Each `test_*` export gets a fresh App with the module.

import type { Test } from "luna";
import { Armor, Health, Hit } from "game.armor";

export function test_armor_takes_its_share_off_a_hit(t: Test): void {
  const e = t.registry.spawn([[Armor, { reduction: 0.25 }], [Health, { current: 100 }], [Hit, { amount: 20 }]]);
  t.update();
  t.equal(t.registry.get(e, Health)!.current, 85);
  t.equal(t.registry.get(e, Hit)!.amount, 0);
}

export function test_armor_takes_at_most_nine_tenths_off(t: Test): void {
  t.equal(t.invoke("armor.mitigate", { entity: t.registry.spawn([[Armor, { reduction: 0.5 }]]), amount: 8 }).taken, 4);
  const plate = t.registry.spawn([[Armor, { reduction: 3 }], [Health, { current: 1 }], [Hit, { amount: 100 }]]);
  t.update();
  t.equal(t.registry.get(plate, Health)!.current, 0);
}
