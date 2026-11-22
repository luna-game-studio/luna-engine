import { capability, Status } from "luna";

const readSelection = `
import { Selection } from "luna.editor";
import { Waypoint } from "canal.route";
import { Name } from "luna.scene";
const registry = luna.registry;
function nameOf(entity) {
  return registry.get(entity, Name)?.name;
}
const panel = registry.query(Selection).find((entity) => nameOf(entity) === "luna.editor.selection");
const entity = panel && registry.get(panel, Selection).entity;
const leg = entity && registry.get(entity, Waypoint);
if (!leg) return null;
return {
  entity,
  from: nameOf(entity),
  to: nameOf(leg.next),
  travel_seconds: leg.travel_seconds,
};
`;

const saveLeg = `
import { Status } from "luna";
import { Waypoint } from "canal.route";
import { Name } from "luna.scene";
const registry = luna.registry;
const { entity, travel_seconds, previous } = args;
if (registry.get(entity, Waypoint)?.travel_seconds !== previous) {
  throw new Status("CONFLICT", "The waypoint's travel time changed since this edit.");
}
const path = "main.scene";
const { data, hash } = luna.invoke("asset.get", { path });
const name = registry.get(entity, Name)?.name;
const row = Array.isArray(data.entity) && data.entity.find((entry) => entry.name === name);
const saved = (row?.[Waypoint.name] ?? row?.Waypoint)?.travel_seconds;
if (typeof saved !== "number" || Math.fround(saved) !== previous) {
  throw new Status("CONFLICT", "The waypoint's travel time differs from the scene file. Save or undo the field in the inspector first.");
}
registry.set(entity, Waypoint, { travel_seconds });
try {
  return luna.invoke("scene.save", {
    root: registry.parent(entity),
    path,
    expected_hash: hash,
    fields: [{ entity, component: Waypoint.name, field: "travel_seconds" }],
  });
} catch (error) {
  registry.set(entity, Waypoint, { travel_seconds: previous });
  throw error;
}
`;

export function load() {
  capability({
    id: "canal.waypoint.selected",
    summary: "Read the selected waypoint's outgoing leg and the editor session's invocation count.",
    effects: "read_only",
  }, (cx) => {
    const { value: waypoint } = cx.invoke("script.eval", { code: readSelection });
    if (!waypoint) return { waypoint: null };
    const { actions } = cx.invoke("editor.actions", {});
    return { waypoint, editor_invocations: actions.length };
  });

  capability({
    id: "canal.waypoint.tune",
    summary: "Change and save the selected leg's travel time with editor history.",
    effects: "mutating",
    args: { travel_seconds: "number" },
  }, (cx, args) => {
    const seconds = args?.travel_seconds;
    const next = typeof seconds === "number" ? Math.fround(seconds) : NaN;
    if (!Number.isFinite(next) || next <= 0) {
      throw new Status("INVALID", "Travel seconds must be finite and positive.");
    }
    const { value: waypoint } = cx.invoke("script.eval", { code: readSelection });
    if (!waypoint) throw new Status("NOT_FOUND", "Select a waypoint with an outgoing leg.");
    const { entity, travel_seconds: previous } = waypoint;
    const edit = (seconds, before) => ({
      id: "script.eval",
      args: { code: saveLeg, args: { entity, travel_seconds: seconds, previous: before } },
    });
    return cx.invoke("editor.action.submit", {
      source: "canal.waypoint_tool",
      action: edit(next, previous),
      inverse: edit(previous, next),
    });
  });
}
