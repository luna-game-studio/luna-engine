import { blob, capability, component, entity, fromUtf8, system, utf8 } from "luna";
import type { ComponentHandle, Entity, EvalLuna } from "luna";
import { Hierarchy, InvokeResult } from "luna.core";
import { Name, Transform } from "luna.scene";
import { UiCanvas, UiEvent, UiKind, UiPlace, UiWindow } from "luna.ui";

const panelName = "luna.editor.selection";
const selectionName = "luna-editor::Selection";
const prefix = "luna.editor.";

interface Selection {
    entity: Entity;
}

interface Frame {
    panel: Entity;
    select?: Entity;
    forceNative?: boolean;
    hide?: boolean;
}

interface Action {
    id: "script.eval";
    args: { code: string; args: Frame };
}

const runFrame = (luna: EvalLuna, args: Frame): void => {
    const registry = luna.registry;
    const selection = registry.handle(selectionName) as ComponentHandle<Selection>;
    const text = blob("luna-ui::text");
    if (!args.panel) {
        const panel = registry.spawn([
            [Name, { name: registry.symbol(panelName) }],
            [UiKind, { kind: registry.symbol("window") }],
            [UiWindow, { position: [32, 72], size: [272, 152] }],
            [selection, { entity: 0 }],
        ]);
        const add = (name: string, kind: "label" | "button", label: string, offsets: number[]) => {
            const widget = registry.spawn([
                [Name, { name: registry.symbol(prefix + name) }],
                [UiKind, { kind: registry.symbol(kind) }],
                [UiPlace, { offsets }],
            ]);
            registry.attach(widget, panel);
            registry.setBlob(widget, text, utf8(label));
        };
        add("current", "label", "No entity selected", [12, 8, 260, 36]);
        add("previous", "button", "Previous Entity", [12, 44, 132, 88]);
        add("next", "button", "Next Entity", [140, 44, 260, 88]);
        add("pop_out", "button", "Pop Out Panel", [12, 96, 260, 140]);
        return;
    }

    const panel = registry.get(args.panel, Name);
    if (!panel || registry.symbolName(panel.name) !== panelName ||
        !registry.get(args.panel, selection)) return;

    const label = (name: string, value: string) => {
        const widget = registry.query(Name, UiKind).find((e) =>
            registry.symbolName(registry.get(e, Name)!.name) === prefix + name &&
            registry.get(e, Hierarchy)?.parent === args.panel);
        if (widget) registry.setBlob(widget, text, utf8(value));
    };
    if (args.select !== undefined) {
        const name = args.select ? registry.get(args.select, Name) : undefined;
        registry.set(args.panel, selection, { entity: name ? args.select : 0 });
        label("current", name ? registry.symbolName(name.name) : "No entity selected");
    }
    if (args.forceNative !== undefined) {
        registry.set(args.panel, UiWindow, { force_native: args.forceNative });
        label("pop_out", args.forceNative ? "Dock Panel" : "Pop Out Panel");
    }
    if (args.hide) registry.set(args.panel, UiCanvas, { visible: false });
};

// Eval runs in a fresh context. Include the imports and constants the function reads.
const code = `
import { blob, utf8 } from "luna";
import { Hierarchy } from "luna.core";
import { Name } from "luna.scene";
import { UiCanvas, UiKind, UiPlace, UiWindow } from "luna.ui";
const panelName = ${JSON.stringify(panelName)};
const selectionName = ${JSON.stringify(selectionName)};
const prefix = ${JSON.stringify(prefix)};
return (${runFrame.toString()})(luna, args);
`;

export function load(): void {
    const selection = component(selectionName, { entity });
    const actions: Action[] = [];
    let uiSince = 0;
    let resultSince = 0;
    let pending: { tag: bigint; opensPanel: boolean } | undefined;

    capability({
        id: "editor.actions",
        summary: "Returns the editor's invocations in the order they were made.",
        effects: "read_only",
    }, () => ({ actions }));

    system({ name: "luna.editor.update", stage: "update", readsAll: true, run(cx) {
        const registry = cx.registry;
        const nameOf = (e: Entity) => {
            const name = registry.get(e, Name);
            return name ? registry.symbolName(name.name) : undefined;
        };
        const panel = registry.query(selection, Name, UiWindow).find((e) => nameOf(e) === panelName);
        const frame: Frame = { panel: panel ?? 0 };

        const tag = panel || pending?.opensPanel ? pending?.tag : undefined;
        const results = registry.events(InvokeResult, panel || tag !== undefined ? resultSince : 0);
        resultSince = results.next;
        for (let i = 0; tag !== undefined && i < results.len; i++) {
            if (results.tag(i) === tag && results.status(i) < 0) {
                console.error("Editor invocation failed", fromUtf8(results.payload(i)));
            }
        }
        pending = undefined;

        if (!panel) {
            uiSince = registry.events(UiEvent).next;
        } else {
            const selected = registry.get(panel, selection)!.entity;
            if (selected && !registry.get(selected, Transform)) frame.select = 0;
            const native = registry.get(panel, UiWindow)!.force_native;
            const events = registry.events(UiEvent, uiSince);
            uiSince = events.next;
            for (let i = 0; i < events.len; i++) {
                const source = events.source(i);
                const kind = registry.symbolName(events.kind(i));
                if (kind === "close_requested" && source === panel) {
                    if (frame.forceNative ?? native) frame.forceNative = false;
                    else frame.hide = true;
                }
                if (kind !== "pressed" || !source ||
                    registry.get(source, Hierarchy)?.parent !== panel) continue;
                const widget = nameOf(source);
                if (widget === prefix + "pop_out") {
                    frame.forceNative = !(frame.forceNative ?? native);
                }
                if (widget === prefix + "previous" || widget === prefix + "next") {
                    const entities = registry.query(Name, Transform).sort((a, b) => a - b);
                    if (!entities.length) continue;
                    const previous = widget === prefix + "previous";
                    const at = entities.indexOf(frame.select ?? selected);
                    const next = at < 0 && previous ? entities.length - 1 :
                        (at + (previous ? -1 : 1) + entities.length) % entities.length;
                    frame.select = entities[next];
                }
            }
            if (frame.select === undefined && frame.forceNative === undefined && !frame.hide) return;
        }

        const action: Action = { id: "script.eval", args: { code, args: frame } };
        pending = { tag: cx.invoke(action.id, action.args), opensPanel: !panel };
        actions.push(action);
    } });
}
