import { capability } from "luna";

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
}
