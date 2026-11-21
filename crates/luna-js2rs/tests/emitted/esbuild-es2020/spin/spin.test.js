import { Transform } from "luna.scene";
import { Spin } from "game.spin";
function test_a_half_turn_per_second_turns_half_way_in_a_second(t) {
  const e = t.registry.spawn([[Transform, {}], [Spin, { speed: Math.PI }]]);
  t.fixed(60);
  const [x, y, z, w] = t.registry.get(e, Transform).rotation;
  t.assert(
    Math.abs(x) + Math.abs(z) + Math.abs(w) < 1e-4 && Math.abs(Math.abs(y) - 1) < 1e-4,
    `rotation ${[x, y, z, w]}`
  );
}
function test_an_entity_without_speed_keeps_its_rotation(t) {
  const e = t.registry.spawn([[Transform, {}], [Spin, { speed: 0 }]]);
  t.fixed(10);
  t.equal(t.registry.get(e, Transform).rotation, [0, 0, 0, 1]);
}
export {
  test_a_half_turn_per_second_turns_half_way_in_a_second,
  test_an_entity_without_speed_keeps_its_rotation
};
//# sourceMappingURL=spin.test.js.map
