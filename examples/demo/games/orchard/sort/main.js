import { array, blob, bool, capability, component, entity, f64, i32, singleton, Status, symbol, system, u32, utf8 } from "luna";
import {
  UiCanvas, UiColorRect, UiDrawRequest, UiEvent, UiKind, UiLabel, UiLabelSettings,
  UiMouse, UiPlace, UiRoot, UiTransform,
} from "luna.ui";

const FRUIT_SECONDS = 3;
const TARGET_SCORE = 5;
const WIDTH = 780;
const HEIGHT = 510;

const fruits = [
  { name: "Apple", color: [0.96, 0.35, 0.27, 1], body: [[18, 21, 12], [29, 21, 12], [23, 28, 11]] },
  { name: "Pear", color: [0.71, 0.84, 0.32, 1], body: [[23, 16, 8], [23, 26, 10], [23, 29, 13]] },
  { name: "Plum", color: [0.70, 0.49, 0.86, 1], body: [[23, 23, 12], [21, 26, 12]] },
];
const light = [0.92, 0.96, 0.90, 1];
const muted = [0.65, 0.78, 0.71, 1];
const laneTop = lane => 146 + 88 * lane;
const beltStart = 158, beltEnd = 603;
const fruitStart = 167, fruitEnd = 441;

const WAITING = 0;
const COLLECTED = 1;
const WRONG = 2;
const MISSED = 3;

export const Orchard = component("game.orchard.sort::Orchard", {
  score: i32, elapsed: f64, lane: u32, feedback: u32, collected: bool, won: bool, cursor: f64,
  board: entity, scoreNode: entity, statusNode: entity, fruitNode: entity, fruitText: entity,
  restart: entity, buttons: array(entity, 3),
});

function fruitDrawing(fruit) {
  const circle = (x, y, radius, color) =>
    ({ op: "circle", center: [x, y], radius, color, filled: true, width: 1, aa: true });
  return utf8(JSON.stringify([
    ...fruit.body.map(([x, y, radius]) => circle(x, y, radius, fruit.color)),
    circle(17, 19, 3, [1, 1, 1, 0.46]),
    { op: "line", from: [22, 13], to: [25, 5], color: [0.46, 0.32, 0.20, 1], width: 3, aa: true },
    { op: "polygon", points: [[24, 11], [30, 5], [38, 6], [32, 12]], colors: [[0.51, 0.73, 0.39, 1]] },
  ]));
}

function createBoard(cx, screen, text) {
  const node = (parent, kind, offsets, props = [], anchors = [0, 0, 0, 0]) => {
    const parts = [[UiKind, { kind }], [UiPlace, { anchors, offsets }], ...props];
    if (kind !== "button") parts.push([UiMouse, { filter: 2 }]);
    const id = cx.spawn(parts);
    cx.attach(id, parent);
    return id;
  };
  const fill = (parent, box, color) => node(parent, "color_rect", box, [[UiColorRect, { color }]]);
  node(screen, "color_rect", [0, 0, 0, 0],
    [[UiColorRect, { color: [0.034, 0.074, 0.061, 1] }]], [0, 0, 1, 1]);
  const board = node(screen, "color_rect", [-WIDTH / 2, -HEIGHT / 2, WIDTH / 2, HEIGHT / 2], [
    [UiColorRect, { color: [0.069, 0.136, 0.106, 1] }],
    [UiTransform, { pivot_ratio: [0.5, 0.5] }],
  ], [0.5, 0.5, 0.5, 0.5]);
  fill(board, [0, 0, WIDTH, 5], [0.69, 0.82, 0.43, 1]);

  function label(parent, value, box, font_size, font_color = light, h_align = 0) {
    const settings = cx.spawn([[UiLabelSettings, { font_size, font_color }]]);
    const id = node(parent, "label", box, [[UiLabel, { settings, h_align, v_align: 1 }]]);
    cx.setBlob(id, text, utf8(value));
    return id;
  }

  function button(value, box) {
    const id = node(board, "button", box);
    cx.setBlob(id, text, utf8(value));
    return id;
  }

  label(board, "Orchard Sort", [30, 19, 490, 73], 38);
  const scoreNode = label(board, "", [560, 25, 751, 70], 24, light, 1);
  label(board, "Click the Sort button beside the belt with fruit.", [32, 77, 751, 106], 17, muted);
  label(board, "Correct +1  ·  Wrong −1", [32, 103, 751, 130], 17, muted);

  const buttons = fruits.map((fruit, lane) => {
    const y = laneTop(lane);
    fill(board, [30, y, 750, y + 75], [0.105, 0.19, 0.148, 1]);
    fill(board, [30, y, 35, y + 75], fruit.color);
    fill(board, [beltStart, y + 9, beltEnd, y + 66], [0.058, 0.113, 0.092, 1]);
    for (let x = beltStart + 12; x < beltEnd - 17; x += 30) {
      fill(board, [x, y + 60, x + 17, y + 62], [0.18, 0.26, 0.22, 1]);
    }
    label(board, fruit.name + "s", [50, y, 152, y + 75], 21, fruit.color);
    return button("Sort " + fruit.name.toLowerCase() + "s", [620, y + 9, 733, y + 66]);
  });
  const statusNode = label(board, "", [32, 425, 611, 493], 20);
  const restart = button("Restart", [620, 433, 733, 484]);
  const fruitNode = node(board, "control", [fruitStart, laneTop(0) + 14, fruitStart + 158, laneTop(0) + 56],
    [[UiCanvas, {}]]);
  const fruitText = label(fruitNode, "", [48, 0, 158, 42], 16);
  return { board, scoreNode, statusNode, fruitNode, fruitText, restart, buttons };
}

export function load() {
  if (!(Number.isFinite(FRUIT_SECONDS) && FRUIT_SECONDS > 0)) throw Error("FRUIT_SECONDS must be positive");
  if (!(Number.isInteger(TARGET_SCORE) && TARGET_SCORE > 0 && TARGET_SCORE <= 2147483647)) {
    throw Error("TARGET_SCORE must be a positive 32-bit integer");
  }

  const orchard = singleton("game.orchard.sort");
  const text = blob("luna-ui::text");
  const pressed = symbol("pressed");
  const art = fruits.map(fruitDrawing);
  let redraw = true;
  let lastX;
  let lastScale;

  capability({
    id: "orchard.mount", effects: "mutating", args: { screen: "integer" }, idempotent: true,
    summary: "Create the orchard's UI under the screen root.",
  }, (cx, { screen }) => {
    if (cx.get(screen, UiRoot)?.kind !== 0) throw new Status("INVALID", "Expected the screen root");
    if (!cx.get(orchard, Orchard)) cx.insert(orchard, Orchard, createBoard(cx, screen, text));
    return { mounted: true };
  });

  system({
    name: "game.orchard.sort.play", stage: "update",
    query: { read: [UiRoot] },
    reads: [Orchard],
    writes: [Orchard, UiCanvas, UiPlace, UiTransform],
    blobWrites: [text],
    readsEvents: [UiEvent],
    sends: [UiDrawRequest],
    run(chunk) {
      const roots = chunk.read(UiRoot);
      let row = 0;
      while (row < chunk.len && roots.kind(row) !== 0) row++;
      if (row === chunk.len) return;

      const state = chunk.get(orchard, Orchard);
      if (!state) {
        // The capability attaches the UI after the scheduled systems finish.
        chunk.invoke("orchard.mount", { screen: chunk.entity(row) });
        return;
      }

      const width = roots.size(row, 0), height = roots.size(row, 1);
      const scale = Math.min(1, width / (WIDTH + 24), height / (HEIGHT + 24));
      if (scale > 0 && scale !== lastScale) {
        chunk.set(state.board, UiTransform, { scale: [scale, scale] });
        lastScale = scale;
      }

      const events = chunk.events(UiEvent, state.cursor);
      state.cursor = events.next;
      for (let i = 0; i < events.len; i++) {
        if (events.kind(i) !== pressed) continue;
        const source = events.source(i);
        if (source === state.restart) {
          Object.assign(state, { score: 0, elapsed: 0, lane: 0, feedback: WAITING, collected: false, won: false });
          redraw = true;
          continue;
        }
        const lane = state.buttons.indexOf(source);
        if (state.won || lane < 0) continue;
        if (lane === state.lane && !state.collected) {
          state.score++;
          state.collected = true;
          state.feedback = COLLECTED;
          state.won = state.score >= TARGET_SCORE;
        } else {
          state.score = Math.max(-2147483648, state.score - 1);
          state.feedback = WRONG;
        }
        redraw = true;
      }

      if (!state.won && state.score >= TARGET_SCORE) {
        state.won = true;
        redraw = true;
      }
      if (!state.won) {
        state.elapsed += chunk.dt;
        if (state.elapsed >= FRUIT_SECONDS) {
          const intervals = Math.floor(state.elapsed / FRUIT_SECONDS);
          state.elapsed %= FRUIT_SECONDS;
          state.lane = (state.lane + intervals) % fruits.length;
          state.feedback = state.collected ? WAITING : MISSED;
          state.collected = false;
          redraw = true;
        }
      }

      const visible = !state.collected && !state.won;
      if (redraw) {
        const messages = [
          "Fruit is on the belt.",
          "Collected! The next belt is up soon.",
          "Empty belt. −1 point.",
          "Missed a fruit. The next belt is ready.",
        ];
        chunk.setBlob(state.scoreNode, text, utf8("Score " + state.score + " / " + TARGET_SCORE));
        chunk.setBlob(state.statusNode, text, utf8(state.won ? "You win! Orchard sorted." : messages[state.feedback]));
        chunk.set(state.fruitNode, UiCanvas, { visible });
        if (visible) {
          chunk.setBlob(state.fruitText, text, utf8(fruits[state.lane].name + " on belt"));
          chunk.send(UiDrawRequest, { node: state.fruitNode }, art[state.lane]);
        }
      }
      if (visible) {
        const x = Math.round(fruitStart + (fruitEnd - fruitStart) * state.elapsed / FRUIT_SECONDS);
        if (redraw || x !== lastX) {
          const y = laneTop(state.lane) + 14;
          chunk.set(state.fruitNode, UiPlace, { offsets: [x, y, x + 158, y + 42] });
          lastX = x;
        }
      }
      redraw = false;
      chunk.set(orchard, Orchard, state);
    },
  });
}
