import { blob, capability, component, entity, fromUtf8, system, utf8 } from "luna";
import type { ComponentHandle, Entity, EvalLuna, RegistryReader } from "luna";
import { Asset } from "luna.assets";
import { Hierarchy, InvokeResult } from "luna.core";
import { AssetId, Name } from "luna.scene";
import { UiCanvas, UiEvent, UiKind, UiLabel, UiPlace, UiScroll, UiWindow } from "luna.ui";

const panelName = "luna.editor.selection";
const selectionName = "luna-editor::Selection";
const prefix = "luna.editor.";

interface Selection {
    entity: Entity;
}

interface SceneRow {
    entity: Entity;
    name: string;
    depth: number;
    root: Entity;
    asset: string;
    namePath: string;
}

interface SourceFile {
    path: string;
    entries: { name_path: string; line: number; column: number }[];
}

interface Frame {
    panel: Entity;
    rows?: SceneRow[];
    select?: Entity;
    forceNative?: boolean;
    hide?: boolean;
}

interface Action {
    id: "script.eval";
    args: { code: string; args: Frame };
}

function nameOf(registry: RegistryReader, e: Entity): string | undefined {
    const name = registry.get(e, Name);
    return name ? registry.symbolName(name.name) : undefined;
}

function underPanel(registry: RegistryReader, e: Entity, panel: Entity): boolean {
    for (let parent = registry.get(e, Hierarchy)?.parent; parent;
        parent = registry.get(parent, Hierarchy)?.parent) {
        if (parent === panel) return true;
    }
    return false;
}

function assetText(id: bigint): string {
    const digits = "0123456789abcdefghjkmnpqrstvwxyz";
    let text = "";
    for (let i = 0; i < 10; i++) {
        text = digits[Number(id & 31n)] + text;
        id >>= 5n;
    }
    return text;
}

function sceneRows(registry: RegistryReader): SceneRow[] {
    const roots = new Set(registry.query(AssetId).filter((e) => {
        const asset = registry.get(e, Asset);
        return !asset || registry.symbolName(asset.kind) === "scene";
    }));
    const rows: SceneRow[] = [];
    for (const root of [...roots].sort((a, b) => a - b)) {
        let parent = registry.get(root, Hierarchy)?.parent;
        while (parent && !roots.has(parent)) parent = registry.get(parent, Hierarchy)?.parent;
        if (parent) continue;
        const stack = [{ entity: root, depth: 0, root, asset: "", namePath: "" }];
        while (stack.length) {
            const row = stack.pop()!;
            const name = nameOf(registry, row.entity) || "Entity " + row.entity;
            const id = registry.get(row.entity, AssetId)?.id;
            if (id) {
                row.root = row.entity;
                row.asset = assetText(id);
                row.namePath = "root";
            } else {
                row.namePath = row.namePath === "root" ? name : row.namePath + "/" + name;
            }
            rows.push({ ...row, name });
            const children: Entity[] = [];
            for (let child = registry.get(row.entity, Hierarchy)?.first_child;
                child; child = registry.get(child, Hierarchy)?.next_sibling) children.push(child);
            for (const entity of children.reverse()) stack.push({ ...row, entity, depth: row.depth + 1 });
        }
    }
    return rows;
}

const runFrame = (luna: EvalLuna, args: Frame): void => {
    const registry = luna.registry;
    const selection = registry.handle(selectionName) as ComponentHandle<Selection>;
    const text = blob("luna-ui::text");
    const panel = args.panel || registry.spawn([
            [Name, { name: registry.symbol(panelName) }],
            [UiKind, { kind: registry.symbol("window") }],
            [UiWindow, { position: [32, 52], size: [696, 514] }],
            [selection, { entity: 0 }],
    ]);
    if (nameOf(registry, panel) !== panelName || !registry.get(panel, selection)) return;

    const widgets = new Map<string, Entity>();
    for (const e of registry.query(Name, UiKind)) {
        if (underPanel(registry, e, panel)) {
            const name = nameOf(registry, e);
            if (name?.startsWith(prefix)) widgets.set(name.slice(prefix.length), e);
        }
    }
    const add = (name: string, kind: string, label: string, offsets: number[],
        parent = panel, parts: [ComponentHandle, object][] = []) => {
        const widget = registry.spawn([
            [Name, { name: registry.symbol(prefix + name) }],
            [UiKind, { kind: registry.symbol(kind) }],
            [UiPlace, { offsets }],
            ...parts,
        ]);
        registry.attach(widget, parent);
        if (label) registry.setBlob(widget, text, utf8(label));
        widgets.set(name, widget);
        return widget;
    };
    const label = (name: string, value: string) => registry.setBlob(widgets.get(name)!, text, utf8(value));

    if (!args.panel) {
        add("tree_title", "label", "Scene", [12, 8, 270, 36]);
        const scroll = add("tree", "scroll_container", "", [12, 36, 274, 453], panel,
            [[UiScroll, { horizontal_mode: 0, vertical_mode: 4, follow_focus: true }]]);
        const tree = add("tree_content", "control", "", [0, 0, 0, 0], scroll);
        registry.set(tree, UiPlace, { size_flags: [3, 0] });
        add("current", "label", "No entity selected", [288, 8, 680, 36]);
        add("source", "label", "", [288, 36, 680, 64], panel, [[UiLabel, { clip_text: true }]]);
        add("previous", "button", "Previous", [12, 464, 95, 502]);
        add("next", "button", "Next", [100, 464, 177, 502]);
        add("pop_out", "button", "Pop Out Panel", [533, 464, 680, 502]);
    }
    if (args.rows) {
        const tree = widgets.get("tree_content")!;
        const assets = luna.invoke("asset.list") as { id: string; path: string }[];
        const paths = new Map(assets.map((asset) => [asset.id, asset.path]));
        for (const [name, e] of widgets) {
            if (name.startsWith("entity.")) registry.despawn(e);
        }
        for (const [i, row] of args.rows.entries()) {
            const path = paths.get(row.asset);
            add("entity." + row.entity, "button", path ? row.name + "  " + path : row.name,
                [Math.min(row.depth, 10) * 14, i * 30, 246, i * 30 + 28], tree,
                [[UiLabel, { h_align: 0, clip_text: true }]]);
        }
        registry.set(tree, UiPlace, { min_size: [0, args.rows.length * 30] });
    }
    if (args.select !== undefined) {
        const row = (args.rows ?? sceneRows(registry)).find((row) => row.entity === args.select);
        registry.set(panel, selection, { entity: row?.entity ?? 0 });
        label("current", row?.name ?? "No entity selected");
        let source = "";
        if (row?.asset) {
            try {
                const file = luna.invoke("asset.get", { id: row.asset }) as SourceFile;
                const entry = file.entries.find((entry) => entry.name_path === row.namePath);
                source = entry ? file.path + ":" + entry.line + ":" + entry.column : file.path;
            } catch (error) {
                console.error(String(error));
            }
        }
        label("source", source);
    }
    if (args.forceNative !== undefined) {
        registry.set(panel, UiWindow, { force_native: args.forceNative });
        label("pop_out", args.forceNative ? "Dock Panel" : "Pop Out Panel");
    }
    if (args.hide) registry.set(panel, UiCanvas, { visible: false });
};

// Eval runs in a fresh context. Include the imports and constants the function reads.
const code = `
import { blob, utf8 } from "luna";
import { Asset } from "luna.assets";
import { Hierarchy } from "luna.core";
import { AssetId, Name } from "luna.scene";
import { UiCanvas, UiKind, UiLabel, UiPlace, UiScroll, UiWindow } from "luna.ui";
const panelName = ${JSON.stringify(panelName)};
const selectionName = ${JSON.stringify(selectionName)};
const prefix = ${JSON.stringify(prefix)};
${nameOf.toString()}
${underPanel.toString()}
${assetText.toString()}
${sceneRows.toString()}
return (${runFrame.toString()})(luna, args);
`;

export function load(): void {
    const selection = component(selectionName, { entity });
    const actions: Action[] = [];
    let uiSince = 0;
    let resultSince = 0;
    let pending: { tag: bigint; opensPanel: boolean } | undefined;
    let tree = "";

    capability({
        id: "editor.actions",
        summary: "Returns the editor's invocations in the order they were made.",
        effects: "read_only",
    }, () => ({ actions }));

    system({ name: "luna.editor.update", stage: "update", readsAll: true, run(cx) {
        const registry = cx.registry;
        const panel = registry.query(selection, Name, UiWindow).find((e) => nameOf(registry, e) === panelName);
        const frame: Frame = { panel: panel ?? 0 };
        const rows = sceneRows(registry);
        const nextTree = JSON.stringify(rows);
        if (!panel || nextTree !== tree) frame.rows = rows;

        const tag = panel || pending?.opensPanel ? pending?.tag : undefined;
        const results = registry.events(InvokeResult, panel || tag !== undefined ? resultSince : 0);
        resultSince = results.next;
        for (let i = 0; tag !== undefined && i < results.len; i++) {
            if (results.tag(i) === tag && results.status(i) < 0) {
                console.error("Editor invocation failed", fromUtf8(results.payload(i)));
                tree = "";
            }
        }
        pending = undefined;

        if (!panel) {
            uiSince = registry.events(UiEvent).next;
        } else {
            const selected = registry.get(panel, selection)!.entity;
            if (selected && (frame.rows || !rows.some((row) => row.entity === selected))) frame.select = selected;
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
                if (kind !== "pressed" || !source) continue;
                const parent: Entity | undefined = registry.get(source, Hierarchy)?.parent;
                const widget = nameOf(registry, source);
                if (parent && nameOf(registry, parent) === prefix + "tree_content" && underPanel(registry, parent, panel)) {
                    const row = rows.find((row) => widget === prefix + "entity." + row.entity);
                    if (row) frame.select = row.entity;
                }
                if (parent !== panel) continue;
                if (widget === prefix + "pop_out") {
                    frame.forceNative = !(frame.forceNative ?? native);
                }
                if (widget === prefix + "previous" || widget === prefix + "next") {
                    const entities = rows.filter((row) => row.entity !== row.root).map((row) => row.entity);
                    if (!entities.length) continue;
                    const previous = widget === prefix + "previous";
                    const at = entities.indexOf(frame.select ?? selected);
                    const next = at < 0 && previous ? entities.length - 1 :
                        (at + (previous ? -1 : 1) + entities.length) % entities.length;
                    frame.select = entities[next];
                }
            }
            if (!frame.rows && frame.select === undefined && frame.forceNative === undefined && !frame.hide) return;
        }

        tree = nextTree;
        const action: Action = { id: "script.eval", args: { code, args: frame } };
        pending = { tag: cx.invoke(action.id, action.args), opensPanel: !panel };
        actions.push(action);
    } });
}
