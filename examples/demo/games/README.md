# Script game examples

Run a native window from the repository root. The projects load their JavaScript directly.

```sh
cargo run -p luna-demo --example script_game -- orchard
cargo run -p luna-demo --example script_game -- rainroot
cargo run -p luna-demo --example script_game -- canal
```

Add `--features vulkan` before `--` to enable the Vulkan backend.

## Orchard Sort

Apples, pears and plums appear in turn. Click the matching **Sort** button to earn a point.
Clicking an empty belt costs a point. Score five points to win. **Restart** brings back the
apple and clears the score.

Save changes to `FRUIT_SECONDS` and `TARGET_SCORE` while the game runs to try a different pace
or target. Restart to play a fresh round with the new values. [Orchard script](orchard/sort/main.js)

## Rainroot

Click a tile to turn its pipe clockwise. **Test flow** marks the filled pipes in teal and the
first leak in coral. Reach the garden outlet to win. **Reset** restores the starting board.

For a reproducible round, number the tiles 1–9 from left to right, top to bottom. Check the
starting board, then turn tiles 1, 2, 3, 3, 5, 6, 6, 6, 7 and 9 and test again.
[Rainroot script](rainroot/garden/main.js)

## Canal Delivery

Select **River bend** in the Luna Editor. Change `Waypoint.travel_seconds` from 4 to 8 and
press Enter. From **North dock**, the boat's arrival moves from 8 to 12 seconds. At 6 seconds
its x position moves from 1.5 to 1.25. **Undo** restores the original timing.

To see the route change through the agent link, evaluate this with `script.eval` before and
after the edit. Call `canal.waypoint.selected` to read the selected leg and the editor's
invocation count. [Route scene](canal/main.scene) · [Agent link](../../../docs/demo.md#agents-connecting-through-luna-mcp)

```js
import { Name } from "luna.scene";
import { Waypoint } from "canal.route";
const registry = luna.registry;
const start = registry.query(Name, Waypoint)
  .find(entity => registry.get(entity, Name).name === "North dock");
return luna.invoke("canal.route.sample", { start, elapsed_seconds: 6 });
```

**Save** writes the edit to `canal/main.scene`. Undo also restores the file if the edit was
saved. With **River bend** selected, invoke `canal.waypoint.tune` with `{ "travel_seconds": 9 }`
to change and save the leg directly. Its invocation and inverse are visible in `editor.actions`
under `canal.waypoint_tool`. The same **Undo** button restores the previous travel time in the
Registry and file. Save or undo a pending inspector change to the field before using the tool.
[Canal project](canal/luna.project) · [Waypoint tool](canal/waypoint-tool/waypoint-tool.js)

## Tests

The tests open the same projects, drive the controls and check the results through the
public UI and scripting interfaces.

```sh
cargo test -p luna-demo --test script_games
```
