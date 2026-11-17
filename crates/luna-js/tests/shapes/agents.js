// The agents shape of docs/research/js-jit.md §3.1, written anew from its description:
// `count` instances of four classes extending one base class, a polymorphic
// `think(world, t)` with `super` calls, string states compared by `switch` and `===`, a Map
// memory with string keys, and template-literal logs. `setup(count)`, then `frame()` once a
// frame; `checksum()` is the FNV-1a hash of every agent's state, position and health, and the
// logs written.
class Agent {
  constructor(id) {
    this.id = id;
    this.x = id % 100;
    this.y = (id * 7) % 100;
    this.hp = 60 + (id % 41);
    this.state = "idle";
    this.memory = new Map();
  }
  think(world, t) {
    this.memory.set("seen", t);
    if (this.hp < 20 && this.state !== "flee") this.state = "flee";
    return this.state;
  }
  log(world, what) {
    if (world.logs.length < 1000) world.logs.push(`${this.kind()} ${this.id} ${what}`);
  }
}

class Grunt extends Agent {
  kind() { return "grunt"; }
  think(world, t) {
    switch (super.think(world, t)) {
      case "idle":
        if ((t + this.id) % 9 === 0) this.state = "attack";
        break;
      case "attack":
        world.damage += 3;
        this.hp -= 2;
        if (this.hp < 40) this.state = "idle";
        break;
      case "flee":
        this.x = (this.x + 2) % 100;
        this.hp += 6;
        if (this.hp >= 80) { this.state = "idle"; this.log(world, "recovered"); }
        break;
    }
    return this.state;
  }
}

class Archer extends Agent {
  kind() { return "archer"; }
  think(world, t) {
    const state = super.think(world, t);
    if (state === "idle") {
      const last = this.memory.get("target") ?? -1;
      const target = (this.id * 13 + t) % 997;
      if (target !== last && target % 5 === 0) { this.state = "aim"; this.memory.set("target", target); }
    } else if (state === "aim") {
      world.damage += 1;
      this.state = "idle";
    } else if (state === "flee") {
      this.y = (this.y + 3) % 100;
      this.hp += 4;
      if (this.hp >= 70) this.state = "idle";
    }
    return this.state;
  }
}

class Medic extends Agent {
  kind() { return "medic"; }
  think(world, t) {
    switch (super.think(world, t)) {
      case "idle":
        if (world.damage > 0) { this.state = "heal"; }
        break;
      case "heal":
        world.damage = Math.max(0, world.damage - 4);
        this.hp -= 1;
        this.state = "idle";
        break;
      case "flee":
        this.hp += 10;
        if (this.hp >= 90) { this.state = "idle"; this.log(world, "back"); }
        break;
    }
    return this.state;
  }
}

class Scout extends Agent {
  kind() { return "scout"; }
  think(world, t) {
    const state = super.think(world, t);
    if (state === "idle" || state === "move") {
      this.x = (this.x + (this.id % 3) + 1) % 100;
      this.y = (this.y + (this.id % 5) + 1) % 100;
      this.state = this.x === this.y ? "report" : "move";
      this.hp -= 1;
    } else if (state === "report") {
      this.memory.set(`spot ${this.x}`, t);
      this.log(world, `saw ${this.x},${this.y}`);
      this.state = "idle";
    } else if (state === "flee") {
      this.hp += 8;
      if (this.hp >= 60) this.state = "idle";
    }
    return this.state;
  }
}

var agents, world, tick;

function setup(count) {
  const kinds = [Grunt, Archer, Medic, Scout];
  agents = [];
  for (let i = 0; i < count; i++) agents.push(new kinds[i % 4](i));
  world = { damage: 0, logs: [] };
  tick = 0;
}

function frame() {
  tick++;
  for (const agent of agents) agent.think(world, tick);
}

function checksum() {
  let h = 0x811c9dc5;
  const mix = (n) => { h = Math.imul(h ^ (n & 0xff), 16777619) >>> 0; };
  for (const agent of agents) {
    for (let k = 0; k < agent.state.length; k++) mix(agent.state.charCodeAt(k));
    mix(agent.x); mix(agent.y); mix(agent.hp);
  }
  return h.toString(16).padStart(8, "0") + "/" + world.logs.length;
}
