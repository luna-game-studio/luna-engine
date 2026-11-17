// The combat shape of docs/research/js-jit.md §3.1, written anew from its description:
// `game.combat`'s `apply_damage` (examples/gameplay/scripts/combat/combat.ts) over `zones` zones
// of 8 targets, each zone firing once a step (10,000 hits for 1,250 zones). `get` returns a
// fresh record per call, as the interpreted runtime's `chunk.get` does; the `hurt` Map,
// `slice`, `for … of`, `Math.fround`, a hit record per hit pushed to an array, and the records
// written back to Float32Array columns. `setup(zones)`, then `frame()` once a step;
// `checksum()` is the FNV-1a hash of the health column's bytes and the hits of the last step.
var zoneCount, damage, members, current, maximum, hits;

function setup(zones) {
  zoneCount = zones;
  damage = new Float32Array(zones);
  members = [];
  const targets = zones * 8;
  current = new Float32Array(targets);
  maximum = new Float32Array(targets);
  for (let z = 0; z < zones; z++) {
    damage[z] = 0.5 + (z % 7) * 0.25;
    const inside = [];
    // Each zone holds 8 targets, spread so that zones share some of them.
    for (let k = 0; k < 8; k++) inside.push((z * 8 + k * 37) % targets);
    // Room past the count, as the component's fixed array has.
    inside.push(-1, -1);
    members.push(inside);
  }
  for (let t = 0; t < targets; t++) {
    maximum[t] = 50 + (t % 11) * 5;
    current[t] = maximum[t];
  }
}

function get(kind, entity) {
  switch (kind) {
    case "zone": return { damage: damage[entity] };
    case "inside": return { entities: members[entity], count: 8 };
    case "health": return entity >= 0 ? { current: current[entity], max: maximum[entity] } : undefined;
  }
}

let step = 0;

function frame() {
  step++;
  const hurt = new Map();
  const sent = [];
  for (let source = 0; source < zoneCount; source++) {
    const zone = get("zone", source), set = get("inside", source);
    if (!zone || !set) continue;
    const amount = Math.fround(zone.damage * (1 + ((source + step) % 3)));
    for (const target of set.entities.slice(0, set.count)) {
      const h = hurt.get(target) ?? get("health", target);
      if (!h) continue;
      hurt.set(target, h);
      h.current = Math.max(0, Math.fround(h.current - amount));
      sent.push({ target, source, amount, health: h.current });
    }
  }
  for (const [target, h] of hurt) {
    // A target at 0 is healed back to its maximum, so the damage goes on.
    current[target] = h.current === 0 ? h.max : h.current;
  }
  hits = sent.length;
}

function checksum() {
  let h = 0x811c9dc5;
  const bytes = new Uint8Array(current.buffer);
  for (let i = 0; i < bytes.length; i++) h = Math.imul(h ^ bytes[i], 16777619) >>> 0;
  return h.toString(16).padStart(8, "0") + "/" + hits;
}
