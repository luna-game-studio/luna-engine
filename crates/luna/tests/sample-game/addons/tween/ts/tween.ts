import { component, f32 } from "luna";

/** How far a tween has run, from 0 to 1. */
export const Tween = component("ext.tween::Tween", { t: f32 });

export function load(): void {}
