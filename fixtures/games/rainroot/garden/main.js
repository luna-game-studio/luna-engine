import { array, blob, capability, component, entity, f64, singleton, Status, symbol, system, u8, utf8 } from "luna";
import {
  UiA11y, UiButton, UiDrawRequest, UiEvent, UiKind, UiLabel, UiLabelSettings, UiMouse, UiPlace,
  UiRoot, UiTransform,
} from "luna.ui";
import { gardenArt, HEIGHT, palette, tileRect, WIDTH } from "./art.js";
import { directions, rotateClockwise, startMasks, trace } from "./pipes.js";

const textBlob = blob("luna-ui::text");
const nameBlob = blob("luna-ui::a11y_name");
const valueBlob = blob("luna-ui::a11y_value");

export const Garden = component("game.rainwater::Garden", {
  frame: entity,
  tiles: array(entity, 9),
  checkButton: entity,
  resetButton: entity,
  status: entity,
  detail: entity,
  statusSettings: entity,
  masks: array(u8, 9),
  cursor: f64,
});

function setText(cx, node, text) {
  cx.setBlob(node, textBlob, utf8(text));
}

function showFlow(cx, state, outcome) {
  const heading = outcome ? (outcome.won ? "Garden watered" : "Flow blocked") : "Ready for rain";
  const ink = outcome ? (outcome.won ? palette.garden : palette.alert) : palette.water;
  setText(cx, state.status, heading);
  setText(cx, state.detail, outcome?.message ?? "Test the flow to see where the water goes.");
  cx.set(state.statusSettings, UiLabelSettings, { font_color: ink });
  cx.send(UiDrawRequest, { node: state.frame }, utf8(JSON.stringify(gardenArt(state.masks, outcome))));
  for (let tile = 0; tile < state.tiles.length; tile++) {
    const ports = directions.filter(({ port }) => state.masks[tile] & port).map(({ name }) => name);
    cx.setBlob(state.tiles[tile], valueBlob, utf8("Open " + ports.join(" and ")));
  }
}

function createGarden(cx, screen) {
  const frame = cx.spawn([
    [UiKind, { kind: "control" }], [UiMouse, { filter: 2 }],
    [UiPlace, { anchors: [0.5, 0.5, 0.5, 0.5], offsets: [-WIDTH / 2, -HEIGHT / 2, WIDTH / 2, HEIGHT / 2] }],
    [UiTransform, { pivot_ratio: [0.5, 0.5] }],
  ]);
  cx.attach(frame, screen);

  function labelSettings(size, ink) {
    return cx.spawn([[UiLabelSettings, { font_size: size, font_color: ink }]]);
  }

  function makeLabel(text, offsets, settings, extra = []) {
    const node = cx.spawn([
      [UiKind, { kind: "label" }], [UiLabel, { settings, v_align: 1 }],
      [UiMouse, { filter: 2 }], [UiPlace, { offsets }], ...extra,
    ]);
    cx.attach(node, frame);
    setText(cx, node, text);
    return node;
  }

  function makeButton(text, offsets, tile) {
    const node = cx.spawn([
      [UiKind, { kind: "button" }], [UiButton, { flat: tile !== undefined }],
      [UiPlace, { offsets }],
    ]);
    cx.attach(node, frame);
    if (tile === undefined) {
      setText(cx, node, text);
    } else {
      cx.setBlob(node, nameBlob, utf8("Rotate tile " + (tile + 1) + " clockwise"));
    }
    return node;
  }

  const small = labelSettings(14, palette.water);
  const body = labelSettings(19, palette.muted);
  const statusSettings = labelSettings(30, palette.water);
  makeLabel("RAINWATER GARDEN", [69, 38, 343, 62], small);
  makeLabel("Rainroot", [43, 72, 417, 151], labelSettings(58, palette.paper));
  makeLabel("Click a tile to turn it clockwise.", [46, 171, 414, 204], body);
  makeLabel("Join the inlet to the garden outlet.", [46, 205, 432, 238], body);
  const status = makeLabel("", [62, 276, 408, 323], statusSettings, [[UiA11y, { live: 1 }]]);
  const detail = makeLabel("", [62, 329, 413, 367], labelSettings(16, palette.muted));
  makeLabel("INLET", [469, 109, 540, 135], small);
  makeLabel("OUTLET", [894, 367, 978, 393], labelSettings(14, palette.garden));
  const tiles = startMasks.map((_, index) => makeButton("", tileRect(index), index));
  const checkButton = makeButton("Test flow", [43, 426, 230, 482]);
  const resetButton = makeButton("Reset", [245, 426, 417, 482]);
  return { frame, tiles, checkButton, resetButton, status, detail, statusSettings, masks: startMasks };
}

export function load() {
  const garden = singleton("game.rainwater");
  const pressed = symbol("pressed");
  let lastScale;

  capability({
    id: "rainroot.build", summary: "Builds the Rainroot garden on a screen root.",
    effects: "mutating", idempotent: true, args: { screen: "integer" },
  }, (cx, { screen }) => {
    if (cx.get(screen, UiRoot)?.kind !== 0) throw new Status("INVALID", "Expected the screen root");
    if (!cx.get(garden, Garden)) {
      const state = createGarden(cx, screen);
      cx.insert(garden, Garden, state);
      showFlow(cx, state);
    }
    return { built: true };
  });

  system({
    name: "game.rainwater.input", stage: "update",
    query: { read: [UiRoot] }, reads: [Garden], writes: [Garden, UiLabelSettings, UiTransform],
    blobWrites: [textBlob, valueBlob], readsEvents: [UiEvent], sends: [UiDrawRequest],
    run(chunk) {
      const roots = chunk.read(UiRoot);
      let row = 0;
      while (row < chunk.len && roots.kind(row) !== 0) row++;
      if (row === chunk.len) return;

      const state = chunk.get(garden, Garden);
      if (!state) {
        chunk.invoke("rainroot.build", { screen: chunk.entity(row) });
        return;
      }

      const width = roots.size(row, 0), height = roots.size(row, 1);
      const scale = Math.min(1, width / (WIDTH + 24), height / (HEIGHT + 24));
      if (scale > 0 && scale !== lastScale) {
        chunk.set(state.frame, UiTransform, { scale: [scale, scale] });
        lastScale = scale;
      }

      const events = chunk.events(UiEvent, state.cursor);
      let show = false;
      let outcome;
      for (let i = 0; i < events.len; i++) {
        if (events.kind(i) !== pressed) continue;
        const node = events.source(i);
        const tile = state.tiles.indexOf(node);
        if (tile !== -1) {
          state.masks[tile] = rotateClockwise(state.masks[tile]);
          outcome = undefined;
        } else if (node === state.resetButton) {
          state.masks = [...startMasks];
          outcome = undefined;
        } else if (node === state.checkButton) {
          outcome = trace(state.masks);
        } else {
          continue;
        }
        show = true;
      }
      if (show) showFlow(chunk, state, outcome);
      if (events.next !== state.cursor) {
        state.cursor = events.next;
        chunk.set(garden, Garden, state);
      }
    },
  });
}
