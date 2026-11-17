import { component, f32 } from "luna";

/** An entity's health. */
export const Health = component("game.combat::Health", { current: f32 });

export function load() {}
