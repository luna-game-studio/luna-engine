import { system } from "luna";
import { RelayRules } from "relay";

// The next deployment uses these values when the script reloads.
const PULSE_DAMAGE = 24;
const SHIELD_RECOVERY = 18;

export function load() {
  let applied = false;
  system({
    name: "relay.director.tune",
    stage: "update",
    query: { writeMarked: [RelayRules] },
    run(chunk) {
      if (applied || chunk.len === 0) return;
      const rules = chunk.write(RelayRules);
      rules.setPulse_damage(0, PULSE_DAMAGE);
      rules.setShield_recovery(0, SHIELD_RECOVERY);
      applied = true;
    },
  });
}
