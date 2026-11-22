import { blob, capability, component, entity, fromUtf8, hint, math, system, u32, utf8 } from "luna";
import type { ComponentHandle, Entity, EvalLuna, EvalRegistry, FieldDesc, RegistryReader } from "luna";
import { Asset } from "luna.assets";
import { Disabled, InvokeResult, Prefab, ProjectFileChanged } from "luna.core";
import { AssetId, Name } from "luna.scene";
import { UiCanvas, UiColorRect, UiEvent, UiKind, UiLabel, UiPlace, UiScroll, UiTextEdit, UiWindow } from "luna.ui";

const panelName = "luna.editor.selection";
const selectionName = "luna-editor::Selection";
const noteName = "luna-editor::Note";
const notesPath = "notes.scene";
const noteText = "luna-editor::note_text";
const noteContext = "luna-editor::note_context";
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
    source_path: string;
    entries: { name_path: string; line: number; column: number }[];
}

interface SourceLocation {
    path: string;
    line: number | null;
    column: number | null;
}

interface Edit {
    entity: Entity;
    key: string;
    input: string;
}

interface SceneField {
    entity: Entity;
    component: string;
    field: string;
}

interface FieldSource {
    before: string | null;
    after: string | null;
    had_component: boolean;
    had_entry: boolean;
}

interface Change extends SceneField {
    root: Entity;
    asset: string;
    before: string[];
    after: string[];
    action: number;
    order: number;
    source?: FieldSource;
    saved?: boolean;
}

type Operation = { edit: Edit } | { note: string } | { save: Entity } | { undo: true } |
    { restore: Change; preceding?: Change[] };

interface Frame {
    panel: Entity;
    rows?: SceneRow[];
    select?: Entity;
    forceNative?: boolean;
    hide?: boolean;
    operations?: Operation[];
    history?: Change[];
    action?: number;
    inspect?: boolean;
    refresh?: boolean;
    filesChanged?: boolean;
}

interface Invocation {
    id: "script.eval";
    args: { code: string; args: Frame };
}

interface Action extends Invocation {
    inverses?: Invocation[];
}

interface FrameResult {
    added: Change[];
    saved: Change[];
    history?: Change[];
}

function nameOf(registry: RegistryReader, e: Entity): string | undefined {
    return registry.get(e, Name)?.name;
}

function underPanel(registry: RegistryReader, e: Entity, panel: Entity): boolean {
    for (let parent = registry.parent(e); parent;
        parent = registry.parent(parent)) {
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
        return !asset || asset.kind === "scene";
    }));
    const rows: SceneRow[] = [];
    for (const root of [...roots].sort((a, b) => a - b)) {
        let parent = registry.parent(root);
        while (parent && !roots.has(parent)) parent = registry.parent(parent);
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
            for (const entity of registry.children(row.entity).reverse()) stack.push({ ...row, entity, depth: row.depth + 1 });
        }
    }
    return rows;
}

type Scalar = number | boolean | bigint | string;
type Value = Scalar | Scalar[];

function fieldsOf(registry: RegistryReader, e: Entity) {
    return registry.components(e).sort().flatMap((name) => {
        if (name === Name.name || name === AssetId.name || name === Asset.name ||
            name === "luna-scene::PrefabInstance") return [];
        const handle = registry.handle(name);
        if (handle.desc.flags?.some((f) => f === "output" || f === "managed" || f === "transient")) return [];
        const value = registry.get(e, handle) as Record<string, Value> | undefined;
        return value ? [{ handle, value }] : [];
    });
}

function encoded(value: Value): string[] {
    return (Array.isArray(value) ? value : [value]).map((v) => Object.is(v, -0) ? "-0" : String(v));
}

function sameValue(a: string[], b: string[]): boolean {
    return a.length === b.length && a.every((value, i) => value === b[i]);
}

function sameField(a: SceneField, b: SceneField): boolean {
    return a.entity === b.entity && a.component === b.component && a.field === b.field;
}

function fieldLabel(field: FieldDesc): string {
    const hint = field.hint;
    if (hint && "unit" in hint) return field.name + " (" + hint.unit + ")";
    return field.name;
}

function fieldHelp(field: FieldDesc): string {
    const hint = field.hint;
    if (hint && "values" in hint) return "Choices — " + Object.keys(hint.values).join(", ");
    if (hint && "flags" in hint) return "Flags separated by | — " + Object.keys(hint.flags).join(", ");
    if (hint && "color" in hint) {
        return hint.color + (field.count === 4 ? " RGBA channels or #RRGGBBAA" : " RGB channels or #RRGGBB");
    }
    if (field.kind === "entity") return "Unique entity name, entity id, or none";
    return fieldLabel(field);
}

function srgbSwatch(field: FieldDesc, value: Value): [number, number, number, number] {
    const [r, g, b, a = 1] = value as number[];
    const hint = field.hint;
    if (hint && "color" in hint && hint.color === "linear") {
        const encode = (c: number) => c <= 0.0031308 ? 12.92 * c : 1.055 * math.pow(c, 1 / 2.4) - 0.055;
        return [encode(r), encode(g), encode(b), a];
    }
    return [r, g, b, a];
}

function fieldText(registry: RegistryReader, field: FieldDesc, value: Value): string {
    const hint = field.hint;
    const format = (v: Scalar): string => {
        if (field.kind === "entity") {
            if (!v) return "none";
            const name = nameOf(registry, Number(v));
            return name ? name + " #" + v : String(v);
        }
        if (hint && "values" in hint) {
            return Object.keys(hint.values).find((key) => BigInt(hint.values[key]) === BigInt(v)) ?? String(v);
        }
        if (hint && "flags" in hint) {
            const bits = BigInt(v);
            const names = Object.keys(hint.flags).filter((key) => (bits & BigInt(hint.flags[key])) !== 0n);
            const known = names.reduce((mask, key) => mask | BigInt(hint.flags[key]), 0n);
            if (known === bits && names.length) return names.join(" | ");
        }
        if (field.kind === "f32" && typeof v === "number" && Number.isFinite(v)) {
            for (let digits = 1; digits < 9; digits++) {
                const text = v.toPrecision(digits);
                if (Math.fround(Number(text)) === v) return String(Number(text));
            }
        }
        return String(v);
    };
    return Array.isArray(value) ? value.map(format).join(", ") : format(value);
}

function readField(registry: EvalRegistry, field: FieldDesc, input: string): Value {
    const hint = field.hint;
    const hex = input.trim();
    if (hint && "color" in hint && hex.startsWith("#")) {
        const channels = hex.slice(1).match(/[0-9a-f]{2}/gi);
        if (!channels || !/^#[0-9a-f]+$/i.test(hex) || channels.length * 2 !== hex.length - 1 ||
            (channels.length !== 3 && channels.length !== field.count)) throw new Error(fieldHelp(field));
        if (field.count === 4 && channels.length === 3) channels.push("ff");
        return channels.map((channel, i) => {
            const s = parseInt(channel, 16) / 255;
            const v = i === 3 || hint.color === "srgb" ? s :
                (s <= 0.04045 ? s / 12.92 : math.pow((s + 0.055) / 1.055, 2.4));
            return field.kind === "f32" ? Math.fround(v) : v;
        });
    }
    const scalar = (text: string): Scalar => {
        text = text.trim();
        if (field.kind === "entity") {
            if (text === "none" || text === "0" || !text) return 0;
            const candidates = [...registry.query(), ...registry.query(Prefab),
                ...registry.query(Disabled), ...registry.query(Prefab, Disabled)];
            const id = text.match(/(?:^| #)(\d+)$/);
            if (id && candidates.includes(Number(id[1]))) return Number(id[1]);
            const matches = candidates.filter((e) => nameOf(registry, e) === text);
            if (matches.length === 1) return matches[0];
            throw new Error("Enter a unique entity name or its id.");
        }
        if (hint && "symbol" in hint) return text;
        if (field.kind === "bool") {
            if (text === "true" || text === "false") return text === "true";
            throw new Error("Enter true or false.");
        }
        if (hint && "values" in hint && Object.hasOwn(hint.values, text)) text = String(hint.values[text]);
        if (hint && "flags" in hint && !/^[+-]?\d+$/.test(text)) {
            const names = text.split("|").map((name) => name.trim());
            if (names.some((name) => !Object.hasOwn(hint.flags, name))) {
                throw new Error("Use " + Object.keys(hint.flags).join(" | ") + " or a numeric mask.");
            }
            text = String(names.reduce((mask, name) => mask | BigInt(hint.flags[name]), 0n));
        }
        if (field.kind === "f32" || field.kind === "f64") {
            if (!/^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i.test(text)) throw new Error("Enter a number.");
            const value = Number(text);
            const stored = field.kind === "f32" ? Math.fround(value) : value;
            if (!Number.isFinite(stored)) throw new Error("Number is outside the field's range.");
            return stored;
        }
        if (!/^[+-]?\d+$/.test(text)) {
            const options = hint && "values" in hint ? Object.keys(hint.values).join(", ") : "";
            throw new Error(options ? "Use " + options + " or an integer." : "Enter an integer.");
        }
        const width = Number(field.kind.slice(1));
        const value = BigInt(text);
        const fits = field.kind.startsWith("i") ? BigInt.asIntN(width, value) : BigInt.asUintN(width, value);
        if (value !== fits) throw new Error("Number is outside the field's range.");
        return width === 64 ? value : Number(value);
    };
    if (field.count === 1) return scalar(input);
    const items = input.split(",");
    if (items.length !== field.count) throw new Error("Enter " + field.count + " comma-separated values.");
    return items.map(scalar);
}

function noteEntity(registry: RegistryReader, entity: Entity, source: SourceLocation | null) {
    const components = Object.fromEntries(registry.components(entity).sort()
        .map((name) => [name, registry.get(entity, registry.handle(name))]));
    return { entity, name: nameOf(registry, entity) || "Entity " + entity, source, components };
}

function createNote(luna: EvalLuna, text: string, selected: Entity, sourceOf: (e: Entity) => SourceLocation | null) {
    if (!text.trim()) throw new Error("Enter a note before submitting.");
    if (!selected) throw new Error("Select an entity for the note.");
    const registry = luna.registry;
    const subject = noteEntity(registry, selected, sourceOf(selected));
    const cameraHandle = registry.handle("luna-renderer::Camera") as ComponentHandle<{ active: number; target: Entity }>;
    const camera = registry.query(cameraHandle).find((e) => {
        const value = registry.get(e, cameraHandle)!;
        return value.active && !value.target;
    });
    const cameraSnapshot = camera ? noteEntity(registry, camera, sourceOf(camera)) : null;

    const getFile = <T>(path: string, raw = false): T | undefined => {
        try {
            return luna.invoke("asset.get", { path, raw }) as T;
        } catch (error) {
            if (error instanceof luna.Status && error.code === "NOT_FOUND") return;
            throw error;
        }
    };
    const file = getFile<{ id: string; hash: string }>(notesPath);
    let root = file ? registry.query(AssetId).find((e) => assetText(registry.get(e, AssetId)!.id) === file.id)
        ?? (luna.invoke("scene.load", { path: notesPath }) as { root: Entity }).root : 0;
    const names = new Set(root ? registry.children(root).map((e) => nameOf(registry, e)) : []);
    let index = 1;
    while (names.has("note-" + index) || getFile("notes/note-" + index + ".png", true)) index++;
    const id = "note-" + index;
    const project_path = "notes/" + id + ".png";
    const screenshot = luna.invoke("render.screenshot", { project_path });
    let createdRoot = false;
    let note = 0;
    try {
        if (!root) {
            const assets = luna.invoke("asset.list") as { id: string }[];
            const ids = new Set(assets.map(({ id }) => id));
            let id = 0x2d1506b07a625n;
            while (ids.has(assetText(id))) id++;
            root = registry.spawn([[Name, { name: "root" }], [AssetId, { id }]]);
            createdRoot = true;
        }
        note = registry.spawn([[Name, { name: id }], [registry.handle(noteName), { state: "open" }]]);
        registry.attach(note, root);
        registry.setBlob(note, blob(noteText), utf8(text));
        const context = { entities: [subject], camera: cameraSnapshot, screenshot };
        registry.setBlob(note, blob(noteContext), utf8(JSON.stringify(context, (_key, value) =>
            typeof value === "bigint" || typeof value === "number" && !Number.isFinite(value) ? String(value) : value)));
        luna.invoke("scene.save", { root, path: notesPath, expected_hash: file?.hash });
    } catch (error) {
        if (createdRoot) registry.despawn(root);
        else if (note) registry.despawn(note);
        try {
            luna.invoke("asset.remove", { path: project_path });
        } catch (cleanupError) {
            console.error(String(cleanupError));
        }
        throw error;
    }
    return id;
}

const runFrame = (luna: EvalLuna, args: Frame): FrameResult | undefined => {
    const registry = luna.registry;
    const selection = registry.handle(selectionName) as ComponentHandle<Selection>;
    const text = blob("luna-ui::text");
    const panel = args.panel || registry.spawn([
            [Name, { name: panelName }],
            [UiKind, { kind: "window" }],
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
            [Name, { name: prefix + name }],
            [UiKind, { kind }],
            [UiPlace, { offsets }],
            ...parts,
        ]);
        registry.attach(widget, parent);
        if (label) registry.setBlob(widget, text, utf8(label));
        widgets.set(name, widget);
        return widget;
    };
    const label = (name: string, value: string) => {
        const widget = widgets.get(name);
        if (widget && fromUtf8(registry.blob(widget, text) ?? new Uint8Array()) !== value) {
            registry.setBlob(widget, text, utf8(value));
        }
    };

    if (!args.panel) {
        add("tree_title", "label", "Scene", [12, 8, 270, 36]);
        const scroll = add("tree", "scroll_container", "", [12, 36, 274, 453], panel,
            [[UiScroll, { horizontal_mode: 0, vertical_mode: 4, follow_focus: true }]]);
        const tree = add("tree_content", "control", "", [0, 0, 0, 0], scroll);
        registry.set(tree, UiPlace, { size_flags: [3, 0] });
        add("current", "label", "No entity selected", [288, 8, 680, 36]);
        add("source", "label", "", [288, 36, 680, 64], panel, [[UiLabel, { clip_text: true }]]);
        const scrollFields = add("properties", "scroll_container", "", [288, 66, 680, 366], panel,
            [[UiScroll, { horizontal_mode: 0, vertical_mode: 4, follow_focus: true }]]);
        const fields = add("properties_content", "control", "", [0, 0, 0, 0], scrollFields);
        registry.set(fields, UiPlace, { size_flags: [3, 0] });
        add("note_label", "label", "Note for Agent (Enter to save)", [288, 370, 680, 391]);
        const noteInput = add("note_text", "line_edit", "", [288, 394, 680, 426]);
        registry.setBlob(noteInput, blob("luna-ui::a11y_name"), utf8("Note for Agent"));
        add("status", "label", "", [288, 430, 680, 453], panel, [[UiLabel, { clip_text: true }]]);
        add("previous", "button", "Previous", [12, 464, 95, 502]);
        add("next", "button", "Next", [100, 464, 177, 502]);
        add("save", "button", "Save", [288, 464, 384, 502]);
        add("undo", "button", "Undo", [392, 464, 488, 502]);
        add("pop_out", "button", "Pop Out Panel", [533, 464, 680, 502]);
    }
    const rows = args.rows ?? (args.filesChanged ? sceneRows(registry) : undefined);
    if (rows) {
        const tree = widgets.get("tree_content")!;
        const assets = luna.invoke("asset.list") as { id: string; path: string }[];
        const paths = new Map(assets.map((asset) => [asset.id, asset.path]));
        for (const [name, e] of widgets) {
            if (args.rows && name.startsWith("entity.")) registry.despawn(e);
        }
        for (const [i, row] of rows.entries()) {
            const path = paths.get(row.asset);
            const caption = path ? row.name + "  " + path : row.name;
            const name = "entity." + row.entity;
            const widget = args.rows ?
                add(name, "button", caption, [Math.min(row.depth, 10) * 14, i * 30, 246, i * 30 + 28], tree,
                    [[UiLabel, { h_align: 0, clip_text: true }]]) : widgets.get(name);
            if (widget) {
                label(name, caption);
                const tooltip = blob("luna-ui::tooltip");
                if (fromUtf8(registry.blob(widget, tooltip) ?? new Uint8Array()) !== caption) {
                    registry.setBlob(widget, tooltip, utf8(caption));
                }
            }
        }
        if (args.rows) registry.set(tree, UiPlace, { min_size: [0, rows.length * 30] });
    }
    const getRow = (entity: Entity) => (rows ?? sceneRows(registry)).find((row) => row.entity === entity);
    const fileOf = (asset: string) => luna.invoke("asset.get", { id: asset }) as SourceFile;
    const sourceOf = (row: SceneRow | undefined): SourceLocation | null => {
        if (row?.asset) {
            try {
                const file = fileOf(row.asset);
                const entry = file.entries.find((entry) => entry.name_path === row.namePath);
                return { path: file.source_path, line: entry?.line ?? null, column: entry?.column ?? null };
            } catch (error) {
                console.error(String(error));
            }
        }
        return null;
    };
    const showSource = (row: SceneRow | undefined) => {
        const source = sourceOf(row);
        label("source", !source ? "" : source.line ?
            source.path + ":" + source.line + ":" + source.column : source.path);
    };
    if (args.select !== undefined) {
        const row = getRow(args.select);
        registry.set(panel, selection, { entity: row?.entity ?? 0 });
        label("current", row?.name ?? "No entity selected");
        showSource(row);
    }
    const selected = registry.get(panel, selection)!.entity;
    if (args.filesChanged && args.select === undefined) showSource(getRow(selected));
    const properties = widgets.get("properties_content")!;
    const describe = (e: Entity) => e ? fieldsOf(registry, e) : [];
    const fieldKey = (component: string, field: string) => component + "." + field;
    const showField = (key: string, field: FieldDesc, value: Value) => {
        const control = widgets.get("field." + key);
        if (!control || registry.get(control, UiTextEdit)?.editing) return;
        label("field." + key, fieldText(registry, field, value));
        const swatch = widgets.get("swatch." + key);
        if (swatch) {
            const color = srgbSwatch(field, value).map(Math.fround) as [number, number, number, number];
            const previous = registry.get(swatch, UiColorRect)?.color;
            if (previous && color.some((v, i) => !Object.is(v, previous[i]))) {
                registry.set(swatch, UiColorRect, { color });
            }
        }
    };
    if (args.select !== undefined || args.inspect) {
        for (const e of widgets.values()) {
            if (registry.parent(e) === properties) registry.despawn(e);
        }
        let top = 0;
        for (const { handle, value } of describe(selected)) {
            add("component." + handle.name, "label", handle.name.split("::").pop()!,
                [0, top, 370, top + 27], properties, [[UiLabel, { clip_text: true }]]);
            top += 29;
            for (const field of handle.desc.fields) {
                const key = fieldKey(handle.name, field.name);
                const title = fieldLabel(field);
                const color = field.hint && "color" in field.hint;
                add("field_label." + key, "label", title, [6, top, 176, top + 31], properties,
                    [[UiLabel, { clip_text: true }]]);
                const control = add("field." + key, "line_edit", fieldText(registry, field, value[field.name]),
                    [180, top, color ? 332 : 370, top + 31], properties, [[UiTextEdit, { select_all_on_focus: true }]]);
                if (color) {
                    add("swatch." + key, "color_rect", "", [342, top + 4, 369, top + 27], properties,
                        [[UiColorRect, { color: srgbSwatch(field, value[field.name]) }]]);
                }
                registry.setBlob(control, blob("luna-ui::a11y_name"), utf8(title));
                const help = utf8(fieldHelp(field));
                registry.setBlob(control, blob("luna-ui::tooltip"), help);
                registry.setBlob(control, blob("luna-ui::a11y_description"), help);
                top += 34;
            }
        }
        registry.set(properties, UiPlace, { min_size: [0, top] });
        label("status", "");
    }
    if (args.refresh && args.select === undefined && !args.inspect) {
        for (const { handle, value } of describe(selected)) {
            for (const field of handle.desc.fields) {
                showField(fieldKey(handle.name, field.name), field, value[field.name]);
            }
        }
    }
    const result: FrameResult = { added: [], saved: [], history: args.history };
    const history = args.history ?? [];
    const save = (root: Entity, asset: string, fields: (SceneField & { source?: FieldSource })[]) => {
        const path = fileOf(asset).path;
        const saved = luna.invoke("scene.save", { root, path, fields }) as { sources: FieldSource[] };
        label("status", "Saved " + path);
        showSource(getRow(selected));
        return saved.sources;
    };
    const readChange = (change: Change) => {
        const { entity, component, field: name } = change;
        const handle = registry.handle(component);
        const field = handle.desc.fields.find((f) => f.name === name);
        const values = registry.get(entity, handle) as Record<string, Value> | undefined;
        if (!field || !values) throw new Error("The edited field " + name + " is no longer available.");
        const current = values[name];
        if (!sameValue(encoded(current), change.after)) {
            throw new Error(name + " changed in the Registry since the editor edit.");
        }
        return { handle, field, current };
    };
    const restore = (change: Change, preceding: Change[]) => {
        const { entity, component, field: name } = change;
        const { handle, field, current } = readChange(change);
        const decode = (value: string) => {
            if (field.hint && "symbol" in field.hint) return value;
            if (field.kind === "bool") return value === "true";
            if (field.kind === "u64" || field.kind === "i64") return BigInt(value);
            return Number(value);
        };
        const previous = field.count === 1 ? decode(change.before[0]) : change.before.map(decode);
        registry.set(entity, handle, { [name]: previous });
        if (change.saved) {
            try {
                const [source] = save(change.root, change.asset, [{ entity, component, field: name, source: change.source }]);
                if (preceding.length && !change.source) {
                    // A batch saved only its last value. Record the intermediate disk value for the next undo.
                    preceding[0].source!.after = source.after;
                    result.saved.push(preceding[0]);
                }
            } catch (error) {
                registry.set(entity, handle, { [name]: current });
                throw error;
            }
        }
        if (entity === selected) showField(fieldKey(component, name), field, previous);
        label("status", "Undid " + name);
    };
    for (const [order, op] of (args.operations ?? []).entries()) {
        try {
            if ("undo" in op || "restore" in op) {
                const last = history[history.length - 1];
                const change = "restore" in op ? op.restore : last;
                if (change) {
                    const preceding = "restore" in op && op.preceding ? op.preceding :
                        history.filter((previous) => previous !== last && sameField(previous, change));
                    const first = preceding.find((previous) => previous.saved && previous.source);
                    restore(change, first ? [first] : []);
                    if (last?.action === change.action && last.order === change.order) history.pop();
                }
            } else if ("save" in op) {
                const row = getRow(op.save);
                const changes = history.filter((change) => !change.saved &&
                    change.root === row?.root && change.asset === row.asset);
                if (row?.asset && changes.length) {
                    const groups = new Map<string, Change[]>();
                    for (const change of changes) {
                        const key = JSON.stringify([change.entity, change.component, change.field]);
                        const group = groups.get(key) ?? [];
                        group.push(change);
                        groups.set(key, group);
                    }
                    const unique = [...groups.values()];
                    const fields = unique.map((group) => {
                        const latest = group[group.length - 1];
                        readChange(latest);
                        const { entity, component, field } = latest;
                        return { entity, component, field };
                    });
                    const sources = save(row.root, row.asset, fields);
                    for (const [i, group] of unique.entries()) {
                        for (const change of group) {
                            change.saved = true;
                            result.saved.push(change);
                        }
                        group[0].source = sources[i];
                    }
                } else {
                    label("status", "No changes for this scene");
                }
            } else if ("note" in op) {
                const id = createNote(luna, op.note, selected, (entity) => sourceOf(getRow(entity)));
                label("note_text", "");
                label("status", "Saved " + id);
            } else {
                const edit = op.edit;
                for (const { handle, value } of describe(edit.entity)) {
                    const field = handle.desc.fields.find((f) => fieldKey(handle.name, f.name) === edit.key);
                    if (!field) continue;
                    const old = value[field.name];
                    const row = getRow(edit.entity);
                    const before = encoded(old);
                    try {
                        const next = readField(registry, field, edit.input);
                        const after = encoded(next);
                        if (!sameValue(before, after)) {
                            registry.set(edit.entity, handle, { [field.name]: next });
                            const change: Change = {
                                entity: edit.entity, root: row?.root ?? 0, asset: row?.asset ?? "",
                                component: handle.name, field: field.name, before, after, action: args.action!, order,
                            };
                            result.added.push(change);
                            history.push(change);
                        }
                        value[field.name] = next;
                        label("status", "");
                    } finally {
                        if (edit.entity === selected) showField(edit.key, field, value[field.name]);
                    }
                    break;
                }
            }
        } catch (error) {
            label("status", (error as Error).message);
        }
    }
    if (args.forceNative !== undefined) {
        registry.set(panel, UiWindow, { force_native: args.forceNative });
        label("pop_out", args.forceNative ? "Dock Panel" : "Pop Out Panel");
    }
    if (args.hide) registry.set(panel, UiCanvas, { visible: false });
    return result;
};

// Eval runs in a fresh context. Include the imports and constants the function reads.
const code = `
import { blob, fromUtf8, math, utf8 } from "luna";
import { Asset } from "luna.assets";
import { Disabled, Prefab } from "luna.core";
import { AssetId, Name } from "luna.scene";
import { UiCanvas, UiColorRect, UiKind, UiLabel, UiPlace, UiScroll, UiTextEdit, UiWindow } from "luna.ui";
const panelName = ${JSON.stringify(panelName)};
const selectionName = ${JSON.stringify(selectionName)};
const noteName = ${JSON.stringify(noteName)};
const notesPath = ${JSON.stringify(notesPath)};
const noteText = ${JSON.stringify(noteText)};
const noteContext = ${JSON.stringify(noteContext)};
const prefix = ${JSON.stringify(prefix)};
${nameOf.toString()}
${underPanel.toString()}
${assetText.toString()}
${sceneRows.toString()}
${fieldsOf.toString()}
${encoded.toString()}
${sameValue.toString()}
${sameField.toString()}
${fieldLabel.toString()}
${fieldHelp.toString()}
${srgbSwatch.toString()}
${fieldText.toString()}
${readField.toString()}
${noteEntity.toString()}
${createNote.toString()}
return (${runFrame.toString()})(luna, args);
`;

export function load(): void {
    const selection = component(selectionName, { entity });
    component(noteName, { state: hint(u32, { symbol: true }) });
    blob(noteText);
    blob(noteContext);
    const actions: Action[] = [];
    let uiSince = 0;
    let resultSince = 0;
    let fileSince = 0;
    let pending: { tag: bigint; panel: Entity } | undefined;
    let history: Change[] = [];
    let tree = "";
    let inspected = 0;
    let inspectedComponents = "";
    let inspectedValues = "";

    capability({
        id: "editor.actions",
        summary: "Returns the editor's invocations in the order they were made.",
        effects: "read_only",
    }, () => ({ actions }));

    system({ name: "luna.editor.update", stage: "update", readsAll: true, run(cx) {
        const registry = cx.registry;
        const panel = registry.query(selection, Name, UiWindow).find((e) => nameOf(registry, e) === panelName);
        const frame: Frame = { panel: panel ?? 0 };
        const files = registry.events(ProjectFileChanged, panel ? fileSince : 0);
        fileSince = files.next;
        for (let i = 0; panel && i < files.len; i++) {
            if (files.author(i) !== "luna.editor") frame.filesChanged = true;
        }
        const rows = sceneRows(registry);
        const selectionValues = (entity: Entity) => {
            const components = entity ? fieldsOf(registry, entity) : [];
            return {
                layout: components.map(({ handle }) => handle.name).join(","),
                values: JSON.stringify(components.map(({ handle, value }) =>
                    handle.desc.fields.map((field) => fieldText(registry, field, value[field.name])))),
            };
        };
        const nextTree = JSON.stringify(rows);
        if (!panel || nextTree !== tree) frame.rows = rows;

        const tag = pending && (pending.panel === 0 || panel === pending.panel) ? pending.tag : undefined;
        const results = registry.events(InvokeResult, panel || tag !== undefined ? resultSince : 0);
        resultSince = results.next;
        for (let i = 0; tag !== undefined && i < results.len; i++) {
            if (results.tag(i) !== tag) continue;
            if (results.status(i) < 0) {
                console.error("Editor invocation failed", fromUtf8(results.payload(i)));
                tree = "";
                continue;
            }
            const { value } = JSON.parse(fromUtf8(results.payload(i))) as { value?: FrameResult };
            if (!value) continue;
            history = value.history ?? history.concat(value.added);
            for (const change of value.added) {
                const action = actions[change.action];
                const inverse = { panel: pending!.panel, operations: [{ restore: { ...change } }] };
                (action.inverses ??= []).push({ id: "script.eval", args: { code, args: inverse } });
            }
            for (const change of value.saved) {
                for (const inverse of actions[change.action].inverses ?? []) {
                    const op = inverse.args.args.operations![0];
                    if ("restore" in op && op.restore.order === change.order) {
                        op.restore.saved = change.saved;
                        op.restore.source = change.source;
                    }
                }
            }
        }
        pending = undefined;

        if (!panel) {
            history = [];
            uiSince = registry.events(UiEvent).next;
        } else {
            const selected = registry.get(panel, selection)!.entity;
            if (selected && (frame.rows || !rows.some((row) => row.entity === selected))) frame.select = selected;
            const current = selectionValues(selected);
            if (frame.select === undefined && selected !== inspected) frame.select = selected;
            else if (frame.select === undefined && current.layout !== inspectedComponents) frame.inspect = true;
            else if (frame.select === undefined && current.values !== inspectedValues) frame.refresh = true;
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
                if (!source) continue;
                const parent: Entity | undefined = registry.parent(source);
                const widget = nameOf(registry, source);
                const inspectorField = parent && nameOf(registry, parent) === prefix + "properties_content" &&
                    underPanel(registry, parent, panel) && widget?.startsWith(prefix + "field.");
                if (kind === "editing_toggled" && inspectorField && !registry.get(source, UiTextEdit)?.editing) {
                    frame.refresh = true;
                }
                if (kind === "text_submitted" && selected && inspectorField && widget) {
                    (frame.operations ??= []).push({ edit: { entity: selected,
                        key: widget.slice((prefix + "field.").length), input: fromUtf8(events.payload(i)) } });
                }
                if (kind === "text_submitted" && parent === panel && widget === prefix + "note_text") {
                    (frame.operations ??= []).push({ note: fromUtf8(events.payload(i)) });
                }
                if (kind !== "pressed") continue;
                if (parent && nameOf(registry, parent) === prefix + "tree_content" && underPanel(registry, parent, panel)) {
                    const row = rows.find((row) => widget === prefix + "entity." + row.entity);
                    if (row) frame.select = row.entity;
                }
                if (parent !== panel) continue;
                if (widget === prefix + "save") (frame.operations ??= []).push({ save: frame.select ?? selected });
                if (widget === prefix + "undo") (frame.operations ??= []).push({ undo: true });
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
            inspected = frame.select ?? selected;
            const cache = inspected === selected ? current : selectionValues(inspected);
            inspectedComponents = cache.layout;
            inspectedValues = cache.values;
            if (!frame.rows && frame.select === undefined && frame.forceNative === undefined && !frame.hide &&
                !frame.inspect && !frame.refresh && !frame.operations && !frame.filesChanged) return;
        }

        tree = nextTree;
        if (frame.operations) {
            frame.action = actions.length;
            if (frame.operations.some((op) => "save" in op || "undo" in op)) frame.history = history;
            if (frame.operations.length === 1 && "undo" in frame.operations[0] && history.length) {
                const change = history[history.length - 1];
                frame.operations[0] = { restore: change };
            }
        }
        const action: Action = { id: "script.eval", args: { code, args: frame } };
        pending = { tag: cx.invoke(action.id, action.args), panel: frame.panel };
        actions.push(action);
    } });
}
