import { capability, component, entity, f32, hint, Status } from "luna";
import { Transform } from "luna.scene";

export const Waypoint = component("canal.route::Waypoint", {
  next: entity,
  travel_seconds: hint(f32, { unit: "s" }),
});

export function load() {
  capability({
    id: "canal.route.sample",
    summary: "Sample the boat's position and itinerary at an elapsed time.",
    effects: "read_only",
    args: { start: "integer", elapsed_seconds: "number" },
  }, (cx, { start, elapsed_seconds }) => {
    const legs = [];
    const visited = new Set();
    let elapsed = 0;
    let from = start;
    let position;

    if (!Number.isFinite(elapsed_seconds) || elapsed_seconds < 0) {
      throw new Status("INVALID", "Elapsed seconds must be finite and nonnegative.");
    }
    let origin = cx.get(start, Transform)?.translation;
    if (!origin) throw new Status("NOT_FOUND", "The route start has no Transform.");

    for (let leg = cx.get(from, Waypoint); leg; leg = cx.get(from, Waypoint)) {
      const { next, travel_seconds } = leg;
      if (visited.has(from) || !Number.isFinite(travel_seconds) || travel_seconds <= 0) {
        throw new Status("INVALID", "Route legs must be acyclic and take positive seconds.");
      }
      visited.add(from);
      const destination = cx.get(next, Transform)?.translation;
      if (!destination) throw new Status("NOT_FOUND", "A waypoint destination has no Transform.");
      legs.push({ from, to: next, travel_seconds });
      elapsed += travel_seconds;
      if (!position && elapsed_seconds < elapsed) {
        const fraction = 1 - (elapsed - elapsed_seconds) / travel_seconds;
        position = origin.map((value, axis) => value + (destination[axis] - value) * fraction);
      }
      from = next;
      origin = destination;
    }
    return {
      legs,
      arrival_seconds: elapsed,
      position: position ?? origin,
    };
  });
}
