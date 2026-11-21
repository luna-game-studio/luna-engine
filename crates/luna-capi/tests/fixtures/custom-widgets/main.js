import { api, blob, capability, component, hint, symbol, system, u32, utf8 } from "luna";
import { Hierarchy, Time } from "luna.core";
import {
  EventQueue, UiDrawRequest, UiEmitRequest, UiEvent, UiInputLog, UiKind, UiKindDef, UiNode,
  UiPart, UiPlace, UiSettings, UiStyle, UiTheme, UiThemeFallbacks, UiWindow,
} from "luna.ui";

const ClickCount = component("game.js_widget::ClickCount", {
  count: u32,
  event: hint(u32, { symbol: true }),
});

export function load() {
  const ui = api.use("luna.ui.api.v1");
  const badge = symbol("game.js_widget.badge");
  const input = symbol("input"), pressed = symbol("pressed");
  const button = symbol("button"), control = symbol("control"), activate = symbol("activate");
  const custom = symbol("js.clicked"), composed = symbol("js.assembled.clicked");
  const changed = symbol("js.count_changed"), fontSize = symbol("font_size");
  const text = blob("luna-ui::text");
  const themes = ["theme_items", "theme_overrides", "theme_variations"].map(n => blob("luna-ui::" + n));
  let cursor = 0;
  system({
    name: "game.js_widget.update",
    stage: "update",
    query: { read: [Time] },
    reads: [ClickCount, UiPart, UiNode, UiStyle, UiWindow, UiSettings, UiTheme, UiThemeFallbacks, Hierarchy],
    writes: [ClickCount],
    blobReads: themes,
    readsEvents: [UiEvent],
    sends: [UiDrawRequest, UiEmitRequest, EventQueue],
    run(chunk) {
      const events = chunk.events(UiEvent, cursor);
      cursor = events.next;
      for (let i = 0; i < events.len; ++i) {
        const kind = events.kind(i), source = events.source(i);
        let node = 0;
        if (kind === pressed) {
          const part = chunk.get(source, UiPart);
          if (part?.part === activate) node = part.owner;
        }
        if (kind === input && Number(events.i(i, 0)) === 11) {
          // UiInputLog puts the platform InputEvent in the payload.
          const payload = events.payload(i);
          const flags = new DataView(payload.buffer, payload.byteOffset).getUint32(12, true);
          if (!(flags & 16)) node = source;
        }
        const state = node && chunk.get(node, ClickCount);
        if (!state) continue;
        const count = state.count + 1;
        chunk.commands.insert(node, ClickCount, { count, event: state.event });
        const cause = events.cause(i);
        chunk.send(UiEmitRequest, { kind: state.event, cause, source: node,
          item: source === node ? 0 : source, i: [count, 0] }, utf8("click"));
        chunk.send(EventQueue, { kind: changed, cause, source: node });
        chunk.send(EventQueue, { kind: changed, cause, source: node });
        if (state.event === custom) {
          const { value } = ui.theme_resolve({ node, item: fontSize, data_type: 3 });
          chunk.send(UiDrawRequest, { node }, utf8(JSON.stringify([
            { op: "circle", center: [40, 20], radius: value, color: [0.2, 0.7, 0.4, 1],
              filled: true, width: -1, aa: true },
          ])));
        }
      }
    },
  });

  capability({ id: "custom_js.build", summary: "Builds the JavaScript widgets.", effects: "mutating",
    args: { parent: "integer" } },
    (cx, { parent }) => {
      const cmds = cx.commands;
      cmds.spawn([[UiKindDef, { name: badge }], [UiInputLog], [ClickCount, { event: custom }]]);
      const drawn = cmds.spawn([[UiKind, { kind: badge }], [UiPlace, { offsets: [110, 10, 190, 50] }]]);
      cmds.attach(drawn, parent);
      cmds.setBlob(drawn, text, utf8("Script custom"));
      const root = cmds.spawn([
        [UiKind, { kind: control }], [UiPlace, { offsets: [110, 70, 190, 110] }],
        [ClickCount, { event: composed }],
      ]);
      cmds.attach(root, parent);
      const part = cmds.spawn([
        [UiKind, { kind: button }], [UiPlace, { offsets: [0, 0, 80, 40] }],
        [UiPart, { owner: root, part: activate }],
      ]);
      cmds.attach(part, root);
      cmds.setBlob(part, text, utf8("Script assembled"));
      return { drawn, root, part };
    });
}
