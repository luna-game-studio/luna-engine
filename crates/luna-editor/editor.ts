import { array, blob, capability, component, entity, f32, fromUtf8, hint, math, singleton, Status, system, u8, u32, utf8 } from "luna";
import type { CapabilityContext, ComponentHandle, Entity, EvalLuna, EvalRegistry, FieldDesc, RegistryReader, UnloadContext } from "luna";
import { Asset } from "luna.assets";
import { Catalog, Disabled, Prefab, ProjectFileChanged, Time } from "luna.core";
import { ActionSet, GameplayInputBlocked, InputEvent } from "luna.platform";
import { AssetId, GlobalTransform, Name, PrefabInstance, RenderTransform, Transform } from "luna.scene";
import { UiCanvas, UiColorRect, UiEvent, UiGlobal, UiInputLog, UiKind, UiLabel, UiMouse, UiPlace, UiRoot, UiScroll, UiTextEdit, UiWindow } from "luna.ui";

const panelName = "luna.editor.selection";
const selectionName = "luna-editor::Selection";
const noteName = "luna-editor::Note";
const noteAreaName = "luna-editor::NoteArea";
const notesRootName = "luna-editor::NotesRoot";
const notesPath = "notes.scene";
const noteText = "luna-editor::note_text";
const noteContext = "luna-editor::note_context";
const noteMode = { off: 0, armed: 1, dragging: 2, ready: 3 };
const emptyNoteArea = { mode: noteMode.off, start: [0, 0], end: [0, 0] };
const gameViewName = "luna-editor::GameView";
const prefix = "luna.editor.";
const inputKey = 1;
const inputPointerMoved = 9;
const inputMouseButton = 11;
const inputPressed = 16;
const inputRepeat = 32;
const inputFocusLost = 21;
const tools = ["move", "rotate", "scale"];
const transformFields = ["translation", "rotation", "scale"] as const;

interface Selection {
    entity: Entity;
}

interface NoteArea {
    mode: number;
    start: number[];
    end: number[];
}

interface PixelRegion {
    x: number;
    y: number;
    width: number;
    height: number;
}

interface GameView {
    surface: Entity;
    highlighted: Entity;
    tool: number;
}

type Gesture = { type: "begin"; tool: number; point: number[] } |
    { type: "move"; point: number[] } | { type: "end" };

interface Drag {
    entity: Entity;
    tool: number;
    start: number[];
    pivot: number[];
    base: number[];
    x?: number[];
    y?: number[];
    axis?: number[];
}

interface ViewApi {
    ray(input: { point: number[] }): { origin: number[]; direction: number[] };
    project(input: { position: number[] }): { point: number[] };
}

interface SceneRow {
    entity: Entity;
    name: string;
    depth: number;
    root: Entity;
    asset: string;
}

interface SourceFile {
    path: string;
    source_path: string;
    entries: { name_path: string; line: number; column: number }[];
}

interface SourceLocation {
    path: string;
    line: number;
    column: number;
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

type FieldOperation = { edit: Edit } | { save: Entity } | { undo: true } |
    { restore: Change; preceding?: Change[] };
type Operation = FieldOperation | { note: string };

interface Frame {
    panel: Entity;
    rows?: SceneRow[];
    select?: Entity;
    forceNative?: boolean;
    hide?: boolean;
    show?: boolean;
    stop?: boolean;
    inputChanged?: boolean;
    operations?: Operation[];
    noteArea?: NoteArea;
    history?: Change[];
    action?: number;
    inspect?: boolean;
    pick?: number[];
    picked?: boolean;
    gestures?: Gesture[];
    project?: boolean;
    refresh?: boolean;
    filesChanged?: boolean;
    status?: string;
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
        const stack = [{ entity: root, depth: 0, root, asset: "" }];
        while (stack.length) {
            const row = stack.pop()!;
            const name = nameOf(registry, row.entity) || "Entity " + row.entity;
            const id = registry.get(row.entity, AssetId)?.id;
            if (id) {
                row.root = row.entity;
                row.asset = assetText(id);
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

function fieldKey(component: string, field: string): string {
    return component + "." + field;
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

function sceneFieldEdits(
    luna: EvalLuna, args: Pick<Frame, "action" | "history">, getRow: (entity: Entity) => SceneRow | undefined,
    feedback: {
        field: (entity: Entity, key: string, field: FieldDesc, value: Value) => void;
        status: (message: string) => void;
        saved: (path: string) => void;
    },
) {
    const registry = luna.registry;

    function encoded(value: Value): string[] {
        return (Array.isArray(value) ? value : [value]).map((v) => Object.is(v, -0) ? "-0" : String(v));
    }

    function sameValue(a: string[], b: string[]): boolean {
        return a.length === b.length && a.every((value, i) => value === b[i]);
    }

    function sameSceneField(a: Change, b: Change): boolean {
        return a.root === b.root && a.asset === b.asset &&
            a.entity === b.entity && a.component === b.component && a.field === b.field;
    }

    function readField(field: FieldDesc, input: string): Value {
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

    const result: FrameResult = { added: [], saved: [], history: args.history };
    const history = args.history ?? [];
    const save = (root: Entity, asset: string, fields: (SceneField & { source?: FieldSource })[]) => {
        const { path } = luna.invoke("asset.get", { id: asset }) as SourceFile;
        const saved = luna.invoke("scene.save", { root, path, fields }) as { sources: FieldSource[] };
        feedback.saved(path);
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
                if (!change.source) {
                    // A save batch stores the TOML source on its first edit to each field.
                    for (let i = preceding.length - 1; i >= 0; i--) {
                        const savedEdit = preceding[i];
                        if (savedEdit.action > change.action ||
                            (savedEdit.action === change.action && savedEdit.order >= change.order)) continue;
                        if (savedEdit.saved && savedEdit.source && sameSceneField(savedEdit, change)) {
                            savedEdit.source.after = source.after;
                            result.saved.push(savedEdit);
                            break;
                        }
                    }
                }
            } catch (error) {
                registry.set(entity, handle, { [name]: current });
                throw error;
            }
        }
        feedback.field(entity, fieldKey(component, name), field, previous);
        feedback.status("Undid " + name);
    };

    const apply = (op: FieldOperation, order: number) => {
        if ("undo" in op || "restore" in op) {
            const last = history[history.length - 1];
            const change = "restore" in op ? op.restore : last;
            if (change) {
                restore(change, ("restore" in op ? op.preceding : undefined) ?? history);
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
                feedback.status("No changes for this scene");
            }
        } else {
            const edit = op.edit;
            for (const { handle, value } of edit.entity ? fieldsOf(registry, edit.entity) : []) {
                const field = handle.desc.fields.find((f) => fieldKey(handle.name, f.name) === edit.key);
                if (!field) continue;
                const old = value[field.name];
                const row = getRow(edit.entity);
                const before = encoded(old);
                try {
                    const next = readField(field, edit.input);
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
                    feedback.status("");
                } finally {
                    feedback.field(edit.entity, edit.key, field, value[field.name]);
                }
                break;
            }
        }
    };
    return { apply, result };
}

function noteEntity(registry: RegistryReader, entity: Entity, source: SourceLocation | null) {
    const components = Object.fromEntries(registry.components(entity).sort()
        .map((name) => [name, registry.get(entity, registry.handle(name))]));
    return { entity, name: nameOf(registry, entity) || "Entity " + entity, source, components };
}

interface ScreenshotCamera {
    entity: Entity;
    settings: object;
    pose: GlobalTransform;
    clip_from_world: number[];
    size: number[];
}

function noteCamera(registry: RegistryReader, camera: ScreenshotCamera, sourceOf: (e: Entity) => SourceLocation | null) {
    const { entity, settings, ...view } = camera;
    const snapshot = noteEntity(registry, entity, sourceOf(entity));
    snapshot.components["luna-renderer::Camera"] = settings;
    return { ...snapshot, ...view };
}

function findSource(registry: RegistryReader, entity: Entity, fileOf: (asset: string) => SourceFile): SourceLocation | null {
    const seen = new Set<Entity>();
    const resolve = (e: Entity): SourceLocation | null => {
        if (seen.has(e)) return null;
        seen.add(e);
        const path: string[] = [];
        const bases: Entity[] = [];
        for (let node: Entity | undefined = e; node; node = registry.parent(node)) {
            const asset = registry.get(node, AssetId)?.id;
            if (asset) {
                try {
                    const file = fileOf(assetText(asset));
                    const entry = file.entries.find((entry) => entry.name_path === (path.join("/") || "root"));
                    if (entry) return { path: file.source_path, line: entry.line, column: entry.column };
                } catch (error) {
                    console.error(String(error));
                }
            }
            let base = registry.get(node, PrefabInstance)?.prefab;
            for (const name of path) {
                base = base ? registry.children(base).find((part) => nameOf(registry, part) === name) : undefined;
            }
            if (base) bases.push(base);
            const name = nameOf(registry, node);
            if (asset || !name) break;
            path.unshift(name);
        }
        for (const base of bases) {
            const source = resolve(base);
            if (source) return source;
        }
        return null;
    };
    return resolve(entity);
}

function pixelRegion(screen: UiRoot, start: number[], end: number[]): PixelRegion | undefined {
    const size = screen.size.map((n) => Math.round(n * screen.scale));
    const min = start.map((n, i) => Math.max(0, Math.floor(Math.min(n, end[i]))));
    const max = start.map((n, i) => Math.min(size[i], Math.ceil(Math.max(n, end[i]))));
    const [width, height] = max.map((n, i) => n - min[i]);
    if (width > 0 && height > 0) return { x: min[0], y: min[1], width, height };
}

function selectedRegion(luna: EvalLuna, screen: UiRoot, selected: Entity): PixelRegion | undefined {
    const world = pose(luna.registry, selected);
    const api = viewApi(luna);
    if (!world || !api) return;
    try {
        const point = api.project({ position: world.translation }).point;
        if (point.every((n, i) => n >= 0 && n < screen.size[i] * screen.scale)) {
            return pixelRegion(screen, point.map((n) => n - 96), point.map((n) => n + 96));
        }
    } catch {
        // The selected entity's origin is outside the camera's view.
    }
}

function createNote(luna: EvalLuna, text: string, selected: Entity, region: PixelRegion | undefined,
    sourceOf: (e: Entity) => SourceLocation | null) {
    if (!text.trim()) throw new Error("Enter a note before submitting.");
    const registry = luna.registry;
    const entities = selected && registry.components(selected).length ?
        [noteEntity(registry, selected, sourceOf(selected))] : [];
    if (!region && !entities.length) throw new Error("Select an entity or a region for the note.");
    if (!pickHandles(registry)) throw new Error("The renderer is required to capture a note.");

    const getFile = <T>(path: string, raw = false): T | undefined => {
        try {
            return luna.invoke("asset.get", { path, raw }) as T;
        } catch (error) {
            if (error instanceof luna.Status && error.code === "NOT_FOUND") return;
            throw error;
        }
    };
    const file = getFile<{ hash: string }>(notesPath);
    const marker = registry.handle(notesRootName);
    const previous = registry.query(marker)[0];
    let root = 0;
    let captured: string | undefined;
    try {
        if (file) {
            root = (luna.invoke("scene.load", { path: notesPath }) as { root: Entity }).root;
        } else {
            const assets = luna.invoke("asset.list") as { id: string }[];
            const ids = new Set(assets.map(({ id }) => id));
            let id = 0x2d1506b07a625n;
            while (ids.has(assetText(id))) id++;
            root = registry.spawn([[Name, { name: "root" }], [AssetId, { id }]]);
        }
        const names = new Set(registry.children(root).map((e) => nameOf(registry, e)));
        let index = 1;
        while (names.has("note-" + index) || getFile("notes/note-" + index + ".png", true)) index++;
        const id = "note-" + index;
        const project_path = "notes/" + id + ".png";
        const { camera, ...screenshot } = luna.invoke("render.screenshot", { project_path, region, no_replace: true }) as
            { path: string; width: number; height: number; camera: ScreenshotCamera | null };
        captured = project_path;
        const note = registry.spawn([[Name, { name: id }], [registry.handle(noteName), { state: "open" }]]);
        registry.attach(note, root);
        registry.setBlob(note, blob(noteText), utf8(text));
        const context = {
            entities, camera: camera ? noteCamera(registry, camera, sourceOf) : null, screenshot,
            region: { x: region?.x ?? 0, y: region?.y ?? 0, width: screenshot.width, height: screenshot.height },
        };
        const snapshot = JSON.stringify(context, (_key, value) => {
            if (Object.is(value, -0)) return "-0";
            if (typeof value === "bigint" || typeof value === "number" && !Number.isFinite(value)) {
                return String(value);
            }
            return value;
        });
        registry.setBlob(note, blob(noteContext), utf8(snapshot));
        registry.insert(root, marker);
        luna.invoke("scene.save", { root, path: notesPath, expected_hash: file?.hash, no_replace: !file });
        if (previous) registry.despawn(previous);
        return id;
    } catch (error) {
        if (root) registry.despawn(root);
        if (captured) {
            try {
                luna.invoke("asset.remove", { path: captured });
            } catch (cleanupError) {
                console.error(String(cleanupError));
            }
        }
        throw error;
    }
}

function mainCamera(registry: RegistryReader, handle: ComponentHandle<{ active: number; target: Entity }>) {
    return registry.query(handle, GlobalTransform).sort((a, b) => a - b).find((e) => {
        const value = registry.get(e, handle)!;
        return value.active && !value.target;
    });
}

function pickHandles(registry: RegistryReader) {
    try {
        return {
            request: registry.handle("luna-renderer::RenderPick") as ComponentHandle<{ point: number[] }>,
            result: registry.handle("luna-renderer::RenderPickResult") as ComponentHandle<{ entity: Entity }>,
            highlight: registry.handle("luna-renderer::Highlight") as ComponentHandle<{ color: number[] }>,
            camera: registry.handle("luna-renderer::Camera") as ComponentHandle<{ active: number; target: Entity }>,
        };
    } catch {
        return undefined;
    }
}

function captureActions(registry: EvalRegistry, active: boolean) {
    const owner = registry.singleton("luna.editor");
    const capture = blob("luna-editor::action_sets");
    const saved = registry.blob(owner, capture);
    const sets = new Map<Entity, number>(saved?.byteLength ? JSON.parse(fromUtf8(saved)) : []);
    const blocked = !!registry.get(owner, GameplayInputBlocked);
    if (active && !blocked) registry.insert(owner, GameplayInputBlocked);
    if (!active && blocked) registry.remove(owner, GameplayInputBlocked);
    if (active) {
        const ui = registry.symbol("ui");
        let changed = false;
        for (const e of registry.query(ActionSet)) {
            const set = registry.get(e, ActionSet)!;
            if (set.name !== ui && set.enabled) {
                sets.set(e, set.enabled);
                registry.set(e, ActionSet, { enabled: 0 });
                changed = true;
            }
        }
        if (changed) registry.setBlob(owner, capture, utf8(JSON.stringify([...sets])));
    } else if (saved?.byteLength) {
        for (const [e, enabled] of sets) {
            if (registry.get(e, ActionSet)?.enabled === 0) registry.set(e, ActionSet, { enabled });
        }
        registry.setBlob(owner, capture);
    }
}

function pose(registry: RegistryReader, entity: Entity) {
    return registry.get(entity, RenderTransform) ?? registry.get(entity, GlobalTransform);
}

function dot(a: number[], b: number[]): number {
    return a.reduce((sum, value, i) => sum + value * b[i], 0);
}

function cross([x, y, z]: number[], [a, b, c]: number[]): number[] {
    return [y * c - z * b, z * a - x * c, x * b - y * a];
}

function beginDrag(registry: EvalRegistry, api: ViewApi, entity: Entity, gesture: Gesture & { type: "begin" },
    size: number[]): Drag | undefined {
    const transform = registry.get(entity, Transform);
    const position = pose(registry, entity)?.translation;
    if (!transform || !position) return;
    const { tool, point } = gesture;
    const base = transform[transformFields[tool - 1]];
    try {
        const pivot = api.project({ position }).point;
        const drag: Drag = { entity, tool, start: point, pivot, base };
        if (tool === 3) return drag;

        const normal = [...api.ray({ point: size.map((n) => n / 2) }).direction];
        const parent = registry.parent(entity);
        const parentPose = parent ? registry.get(parent, GlobalTransform) : undefined;
        const cofactors = parentPose ? [
            cross(parentPose.y_axis, parentPose.z_axis),
            cross(parentPose.z_axis, parentPose.x_axis),
            cross(parentPose.x_axis, parentPose.y_axis),
        ] : undefined;
        const determinant = parentPose && cofactors ? dot(parentPose.x_axis, cofactors[0]) : 1;
        if (!Number.isFinite(determinant) || Math.abs(determinant) < 1e-10) return;
        const toParent = (vector: number[]) =>
            cofactors?.map((column) => dot(vector, column) / determinant) ?? vector;
        if (tool === 2) {
            const axis = toParent(normal);
            const length = math.hypot(...axis);
            // A reflected parent flips the handedness of an angular displacement.
            drag.axis = axis.map((value) => Math.sign(determinant) * value / length);
            return drag;
        }

        const intersection = (pixel: number[]) => {
            const { origin, direction } = api.ray({ point: pixel });
            const denominator = dot(normal, direction);
            const distance = dot(normal, position.map((value, i) => value - origin[i])) / denominator;
            return origin.map((value, i) => value + distance * direction[i]);
        };
        const at = intersection(point);
        for (const axis of [0, 1]) {
            const sample = [...point];
            const step = point[axis] + 1 < size[axis] ? 1 : -1;
            sample[axis] += step;
            const vector = toParent(intersection(sample).map((value, i) => (value - at[i]) / step));
            if (!vector.every(Number.isFinite)) return;
            if (axis === 0) drag.x = vector;
            else drag.y = vector;
        }
        return drag;
    } catch {
        return undefined;
    }
}

function draggedValue(drag: Drag, point: number[]): number[] | undefined {
    if (drag.tool === 1) {
        const [dx, dy] = point.map((value, i) => value - drag.start[i]);
        return drag.base.map((value, i) => value + dx * drag.x![i] + dy * drag.y![i]);
    }
    const [x0, y0] = drag.start.map((value, i) => value - drag.pivot[i]);
    const [x1, y1] = point.map((value, i) => value - drag.pivot[i]);
    if (drag.tool === 3) {
        const radius = Math.max(1, math.hypot(x0, y0));
        const ratio = Math.max(0.01, math.hypot(x1, y1) / radius);
        return drag.base.map((value) => value * ratio);
    }
    if (math.hypot(x1, y1) < 1) return;
    const angle = (math.atan2(y1, x1) - math.atan2(y0, x0)) / 2;
    const axis = drag.axis!.map((value) => value * math.sin(angle));
    const w = math.cos(angle);
    const v = drag.base.slice(0, 3);
    const oldW = drag.base[3];
    const xyz = cross(axis, v).map((value, i) => value + w * v[i] + oldW * axis[i]);
    return [...xyz, w * oldW - dot(axis, v)];
}

function drawGizmo(registry: EvalRegistry, api: ViewApi | undefined, surface: Entity, selected: Entity, screen: UiRoot) {
    const nodes = new Map(registry.children(surface)
        .map((e) => [nameOf(registry, e), e]));
    const position = selected && registry.get(selected, Transform) ? pose(registry, selected)?.translation : undefined;
    let point: number[] | undefined;
    if (api && position) {
        try {
            const logical = api.project({ position }).point.map((value) => value / screen.scale);
            if (logical.every((value, axis) => value >= 0 && value < screen.size[axis])) point = logical;
        } catch {
            // A point beyond the view has no gizmo.
        }
    }
    const place = (key: string, offsets: [number, number, number, number], label?: string) => {
        const name = prefix + "gizmo." + key;
        const node = nodes.get(name);
        if (node) {
            const visible = registry.get(node, UiCanvas)?.visible;
            if (visible !== !!point) registry.set(node, UiCanvas, { visible: !!point });
            if (point && registry.get(node, UiPlace)?.offsets.some((v, i) => v !== Math.fround(offsets[i]))) {
                registry.set(node, UiPlace, { offsets });
            }
        } else if (point) {
            const parts: [ComponentHandle, object?][] = [
                [Name, { name }],
                [UiKind, { kind: label ? "button" : "color_rect" }],
                [UiPlace, { offsets }],
                [UiCanvas, { visible: true }],
            ];
            if (label) parts.push([UiInputLog]);
            else parts.push([UiColorRect, { color: [1, 0.68, 0.2, 1] }], [UiMouse, { filter: 2 }]);
            const e = registry.spawn(parts);
            registry.attach(e, surface);
            if (label) registry.setBlob(e, blob("luna-ui::text"), utf8(label));
        }
    };
    const [x, y] = point ?? [0, 0];
    place("pivot.horizontal", [x - 10, y - 1, x + 10, y + 1]);
    place("pivot.vertical", [x - 1, y - 10, x + 1, y + 10]);
    const left = Math.max(0, Math.min(x - 111, screen.size[0] - 222));
    const top = y + 64 <= screen.size[1] ? y + 22 : Math.max(0, y - 64);
    for (const [i, key] of tools.entries()) {
        const x = left + i * 76;
        place(key, [x, top, x + 70, top + 42], key[0].toUpperCase() + key.slice(1));
    }
}

function viewApi(luna: EvalLuna): ViewApi | undefined {
    try {
        return luna.api("luna.renderer.view.v1") as ViewApi;
    } catch {
        return undefined;
    }
}

function gizmo(registry: EvalRegistry, api: ViewApi | undefined, surface: Entity, selected: Entity, args: Frame): number {
    const parent = registry.parent(surface);
    const screen = parent ? registry.get(parent, UiRoot) : undefined;
    if (!screen) return 0;
    if (args.project || args.select !== undefined || args.show || args.hide) {
        drawGizmo(registry, api, surface, selected, screen);
    }
    const storage = blob("luna-editor::drag");
    const data = registry.blob(surface, storage);
    let drag: Drag | undefined = data?.byteLength ? JSON.parse(fromUtf8(data)) : undefined;
    if (drag && (drag.entity !== selected || !api)) drag = undefined;
    const edits: Operation[] = [];
    for (const gesture of args.gestures ?? []) {
        if (gesture.type === "end") {
            drag = undefined;
        } else if (gesture.type === "begin") {
            drag = selected && api ?
                beginDrag(registry, api, selected, gesture, screen.size.map((n) => n * screen.scale)) : undefined;
        } else if (drag) {
            const value = draggedValue(drag, gesture.point)?.map(Math.fround);
            if (value?.every(Number.isFinite)) {
                edits.push({ edit: { entity: drag.entity,
                    key: Transform.name + "." + transformFields[drag.tool - 1], input: value.join(", ") } });
            }
        }
    }
    if (edits.length) args.operations = [...edits, ...(args.operations ?? [])];
    if (drag !== undefined && (!data?.byteLength || args.gestures?.some((gesture) => gesture.type === "begin"))) {
        registry.setBlob(surface, storage, utf8(JSON.stringify(drag)));
    } else if (!drag && data?.byteLength) {
        registry.setBlob(surface, storage);
    }
    return drag?.tool ?? 0;
}

function gameView(luna: EvalLuna, panel: Entity, selected: Entity, args: Frame) {
    const registry = luna.registry;
    const active = panel !== 0 && !args.hide && (args.show || registry.get(panel, UiCanvas)?.visible !== false);
    captureActions(registry, active);
    const state = registry.handle(gameViewName) as ComponentHandle<GameView>;
    const owner = registry.singleton("luna.editor");
    let view = registry.get(owner, state);
    if (!view) {
        view = { surface: 0, highlighted: 0, tool: 0 };
        registry.insert(owner, state, view);
    }
    const handles = pickHandles(registry);
    if (!handles) return;
    const api = active ? viewApi(luna) : undefined;
    if (api && (!view.surface || !registry.get(view.surface, UiPlace))) {
        const screen = registry.query(UiRoot)
            .filter((e) => registry.get(e, UiRoot)!.kind === 0)
            .sort((a, b) => registry.get(a, UiRoot)!.layer - registry.get(b, UiRoot)!.layer || a - b)[0];
        if (!screen) return;
        const surface = registry.spawn([
            [Name, { name: prefix + "game_view" }],
            [UiKind, { kind: "control" }],
            [UiPlace, { anchors: [0, 0, 1, 1], offsets: [0, 0, 0, 0] }],
            [UiCanvas, { visible: true }],
            [UiMouse, { filter: 0 }],
            [UiInputLog],
        ]);
        registry.attach(surface, screen);
        view = { surface, highlighted: view.highlighted, tool: 0 };
        registry.set(owner, state, view);
    }
    if (!view.surface || !registry.get(view.surface, UiPlace)) return;
    if (api && args.picked) {
        const hit = registry.get(view.surface, handles.result);
        if (hit) {
            args.select ??= hit.entity;
            registry.remove(view.surface, handles.result);
        }
    }
    if (api && args.pick) registry.insert(view.surface, handles.request, { point: args.pick });
    if (!api) {
        if (registry.get(view.surface, handles.request)) registry.remove(view.surface, handles.request);
        if (registry.get(view.surface, handles.result)) registry.remove(view.surface, handles.result);
    }
    if (registry.get(view.surface, UiCanvas)?.visible !== !!api) {
        registry.set(view.surface, UiCanvas, { visible: !!api });
    }
    const nextSelected = api ? args.select ?? selected : 0;
    const tool = gizmo(registry, api, view.surface, nextSelected, args);
    if (tool !== view.tool) registry.set(owner, state, { tool });
    if (view.highlighted !== nextSelected ||
        (nextSelected && !registry.get(nextSelected, handles.highlight))) {
        const color = [1, Math.fround(0.6), Math.fround(0.1), 1];
        const previous = view.highlighted && registry.get(view.highlighted, handles.highlight);
        if (previous && previous.color.every((v, i) => v === color[i])) {
            registry.remove(view.highlighted, handles.highlight);
        }
        const available = nextSelected && registry.components(nextSelected).length > 0;
        const highlight = available && !registry.get(nextSelected, handles.highlight) ? nextSelected : 0;
        if (highlight) registry.insert(highlight, handles.highlight, { color });
        registry.set(owner, state, { highlighted: highlight });
    }
    return view.surface;
}

const runFrame = (luna: EvalLuna, args: Frame): FrameResult | undefined => {
    const registry = luna.registry;
    const selection = registry.handle(selectionName) as ComponentHandle<Selection>;
    const noteArea = registry.handle(noteAreaName) as ComponentHandle<NoteArea>;
    const text = blob("luna-ui::text");
    const panel = args.stop ? registry.query(selection, Name, UiWindow)
        .find((e) => nameOf(registry, e) === panelName) ?? 0 : args.panel || registry.spawn([
            [Name, { name: panelName }],
            [UiKind, { kind: "window" }],
            [UiWindow, { position: [32, 52], size: [696, 514] }],
            [selection, { entity: 0 }],
    ]);
    if (args.stop && !panel && !registry.query(registry.handle(gameViewName)).length) return;
    if (args.stop) args.hide = true;
    const selectedBefore = panel ? registry.get(panel, selection) : undefined;
    if (!selectedBefore || nameOf(registry, panel) !== panelName) {
        if (args.hide) gameView(luna, 0, 0, args);
        return;
    }
    const surface = gameView(luna, panel, selectedBefore.entity, args);
    const screenRoot = surface ? registry.parent(surface) : undefined;
    const screen = screenRoot ? registry.get(screenRoot, UiRoot) : undefined;
    if (args.show || args.hide) {
        const canvas = { visible: !args.hide };
        if (registry.get(panel, UiCanvas)) registry.set(panel, UiCanvas, canvas);
        else registry.insert(panel, UiCanvas, canvas);
    }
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

    const setNoteArea = (area: NoteArea) => {
        if (area.mode) registry.insert(panel, noteArea, area);
        else if (registry.get(panel, noteArea)) registry.remove(panel, noteArea);
        label("note_region", area.mode ? "Cancel Region" : "Note Region");
        const rect = screen && pixelRegion(screen, area.start, area.end);
        if (area.mode === noteMode.armed) label("status", "Drag a rectangle in the game view.");
        else if (area.mode === noteMode.ready && rect) {
            label("status", "Region selected (" + rect.width + " × " + rect.height + " px)");
        } else if (area.mode === noteMode.off) label("status", "");
        const box = surface && registry.children(surface).find((e) => nameOf(registry, e) === prefix + "note_box");
        if (surface && screen && rect && area.mode === noteMode.dragging) {
            const { x, y, width, height } = rect;
            const scale = screen.scale;
            const offsets: [number, number, number, number] =
                [x / scale, y / scale, (x + width) / scale, (y + height) / scale];
            if (box) {
                registry.set(box, UiCanvas, { visible: true });
                registry.set(box, UiPlace, { offsets });
            } else {
                add("note_box", "color_rect", "", offsets, surface, [
                    [UiColorRect, { color: [0.35, 0.7, 1, 0.3] }], [UiMouse, { filter: 2 }],
                ]);
            }
        } else if (box) registry.set(box, UiCanvas, { visible: false });
    };
    if (args.stop) {
        if (registry.get(panel, noteArea)) setNoteArea(emptyNoteArea);
        return;
    }

    if (!args.panel) {
        add("tree_title", "label", "Scene", [12, 8, 270, 36]);
        const scroll = add("tree", "scroll_container", "", [12, 36, 274, 409], panel,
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
        add("note_region", "button", "Note Region", [12, 415, 274, 453]);
        add("status", "label", "", [288, 430, 680, 453], panel, [[UiLabel, { clip_text: true }]]);
        add("previous", "button", "Previous", [12, 464, 95, 502]);
        add("next", "button", "Next", [100, 464, 177, 502]);
        add("play", "button", "Play [F8]", [182, 464, 278, 502]);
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
    const sourceOf = (entity: Entity) => findSource(registry, entity, fileOf);
    const showSource = (entity: Entity) => {
        const source = sourceOf(entity);
        label("source", source ? source.path + ":" + source.line + ":" + source.column : "");
    };
    if (args.select !== undefined) {
        const row = getRow(args.select);
        const entity = row?.entity ?? (args.select && registry.components(args.select).length ? args.select : 0);
        registry.set(panel, selection, { entity });
        label("current", entity ? row?.name ?? nameOf(registry, entity) ?? "Entity " + entity : "No entity selected");
        showSource(entity);
    }
    const selected = registry.get(panel, selection)!.entity;
    if (args.filesChanged && args.select === undefined) showSource(selected);
    const properties = widgets.get("properties_content")!;
    const describe = (e: Entity) => e ? fieldsOf(registry, e) : [];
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
    if (args.hide && registry.get(panel, noteArea)) setNoteArea(emptyNoteArea);
    else if (args.noteArea) setNoteArea(args.noteArea);
    if (args.status !== undefined) label("status", args.status);
    const edits = sceneFieldEdits(luna, args, getRow, {
        field: (entity, key, field, value) => {
            if (entity === selected) showField(key, field, value);
        },
        status: (message) => label("status", message),
        saved: (path) => {
            label("status", "Saved " + path);
            showSource(selected);
        },
    });
    for (const [order, op] of (args.operations ?? []).entries()) {
        try {
            if ("note" in op) {
                const area = registry.get(panel, noteArea);
                if (area && area.mode !== noteMode.ready) throw new Error("Finish selecting the region before saving.");
                const region = area?.mode === noteMode.ready ?
                    screen && pixelRegion(screen, area.start, area.end) :
                    screen && selected ? selectedRegion(luna, screen, selected) : undefined;
                if (area && !region) throw new Error("Select a visible region before saving.");
                const id = createNote(luna, op.note, selected, region, sourceOf);
                if (area) setNoteArea(emptyNoteArea);
                label("note_text", "");
                label("status", "Saved " + id);
            } else {
                edits.apply(op, order);
            }
        } catch (error) {
            label("status", (error as Error).message);
        }
    }
    if (args.forceNative !== undefined) {
        registry.set(panel, UiWindow, { force_native: args.forceNative });
        label("pop_out", args.forceNative ? "Dock Panel" : "Pop Out Panel");
    }
    return edits.result;
};

// Eval runs in a fresh context. Include the imports and constants the function reads.
const code = `
import { blob, fromUtf8, math, utf8 } from "luna";
import { Asset } from "luna.assets";
import { Disabled, Prefab } from "luna.core";
import { ActionSet, GameplayInputBlocked } from "luna.platform";
import { AssetId, GlobalTransform, Name, PrefabInstance, RenderTransform, Transform } from "luna.scene";
import { UiCanvas, UiColorRect, UiInputLog, UiKind, UiLabel, UiMouse, UiPlace, UiRoot, UiScroll, UiTextEdit, UiWindow } from "luna.ui";
const panelName = ${JSON.stringify(panelName)};
const selectionName = ${JSON.stringify(selectionName)};
const noteName = ${JSON.stringify(noteName)};
const noteAreaName = ${JSON.stringify(noteAreaName)};
const notesRootName = ${JSON.stringify(notesRootName)};
const notesPath = ${JSON.stringify(notesPath)};
const noteText = ${JSON.stringify(noteText)};
const noteContext = ${JSON.stringify(noteContext)};
const noteMode = ${JSON.stringify(noteMode)};
const emptyNoteArea = ${JSON.stringify(emptyNoteArea)};
const gameViewName = ${JSON.stringify(gameViewName)};
const prefix = ${JSON.stringify(prefix)};
const tools = ${JSON.stringify(tools)};
const transformFields = ${JSON.stringify(transformFields)};
${nameOf.toString()}
${underPanel.toString()}
${assetText.toString()}
${sceneRows.toString()}
${fieldsOf.toString()}
${fieldKey.toString()}
${fieldLabel.toString()}
${fieldHelp.toString()}
${srgbSwatch.toString()}
${fieldText.toString()}
${sceneFieldEdits.toString()}
${noteEntity.toString()}
${noteCamera.toString()}
${findSource.toString()}
${pixelRegion.toString()}
${selectedRegion.toString()}
${createNote.toString()}
${mainCamera.toString()}
${pickHandles.toString()}
${pose.toString()}
${dot.toString()}
${cross.toString()}
${beginDrag.toString()}
${draggedValue.toString()}
${drawGizmo.toString()}
${viewApi.toString()}
${gizmo.toString()}
${captureActions.toString()}
${gameView.toString()}
return (${runFrame.toString()})(luna, args);
`;

interface Invocation {
    id: string;
    args: object;
}

interface FrameInvocation extends Invocation {
    id: "script.eval";
    args: { code: string; args: Frame };
}

interface Action extends Invocation {
    frame?: string;
    source: string;
    origin?: string | null;
    status?: number;
    inverses?: Invocation[];
}

function editorActionLog(restored: () => void, frameFailed: () => void) {
    const actions: Action[] = [];
    const submittedUndos: { action: number; source: string; inverse: Invocation }[] = [];
    let dispatchingAction = false;
    let history: Change[] = [];
    let restoreRevision = 0n;

    const syncRestore = (registry: Pick<RegistryReader, "restoreRevision">) => {
        const revision = registry.restoreRevision();
        if (revision === restoreRevision) return;
        restoreRevision = revision;
        history = [];
        submittedUndos.length = 0;
        restored();
    };

    const page = (cx: CapabilityContext, args?: { offset?: number; limit?: number }) => {
        const { offset = 0, limit = 32 } = args ?? {};
        if (!Number.isSafeInteger(offset) || offset < 0 ||
            !Number.isInteger(limit) || limit < 0 || limit > 64) {
            throw new Status("INVALID", "Use a nonnegative offset and a limit from 0 to 64.");
        }
        const page: Action[] = [];
        let bytes = 0;
        for (let i = offset; i < actions.length && page.length < limit; i++) {
            const action = actions[i];
            bytes += utf8(JSON.stringify(action)).length + 1;
            if (page.length && bytes > (15 << 20)) break;
            page.push(action);
        }
        for (;;) {
            const end = offset + page.length;
            const next = limit && end < actions.length ? end : null;
            const result = { actions: page, total: actions.length, next };
            if (!page.length || cx.invocationResultFits(result)) return result;
            if (page.length === 1) throw new Status("FAILED", "This action exceeds the invocation result's byte limit.");
            page.pop();
        }
    };

    const invocation = (value: Partial<Invocation> | undefined): Invocation => {
        if (typeof value?.id !== "string" || !value.id.trim() ||
            !value.args || typeof value.args !== "object" || Array.isArray(value.args)) {
            throw new Status("INVALID", "Supply a capability id and an argument object.");
        }
        return { id: value.id, args: value.args };
    };
    const runAction = (cx: CapabilityContext, action: Action, checkSize = false) => {
        if (dispatchingAction) throw new Status("CONFLICT", "An editor action is already running.");
        action.frame = (cx.get(singleton("luna.core"), Time)?.frame ?? 0n).toString();
        action.origin = cx.invocationOrigin;
        if (checkSize && !cx.invocationResultFits({
            // Leave space for a failure status and for the page cursors as the log grows.
            actions: [{ ...action, status: -2147483648 }],
            total: Number.MAX_SAFE_INTEGER, next: Number.MAX_SAFE_INTEGER,
        })) {
            throw new Status("INVALID", "This action and its inverse must fit in one invocation result.");
        }
        dispatchingAction = true;
        let refused = false;
        try {
            return cx.invoke(action.id, action.args);
        } catch (error) {
            delete action.inverses;
            if (error instanceof Status) {
                refused = error.invocationRefused ?? false;
                action.status = error.status;
                if (error.code === "PANIC" || error.code === "LIMIT") {
                    throw new Status("FAILED", error.message);
                }
            }
            throw error;
        } finally {
            if (!refused) actions.push(action);
            dispatchingAction = false;
        }
    };
    const submittedUndo = () => {
        const entry = submittedUndos[submittedUndos.length - 1];
        return entry && entry.action > (history[history.length - 1]?.action ?? -1) ? entry : undefined;
    };
    const undoSubmitted = (cx: CapabilityContext) => {
        syncRestore(cx);
        const entry = submittedUndo();
        if (!entry) throw new Status("NOT_FOUND", "No submitted edit is next to undo.");
        const value = runAction(cx, { ...entry.inverse, source: entry.source }, true);
        submittedUndos.pop();
        return value;
    };

    const submit = (cx: CapabilityContext, args?: { source?: string; action?: Partial<Invocation>; inverse?: Partial<Invocation> }) => {
        syncRestore(cx);
        const { source, action, inverse } = args ?? {};
        if (typeof source !== "string" || !source.trim()) {
            throw new Status("INVALID", "Supply the name of the submitting tool.");
        }
        const undo = inverse === undefined ? undefined : invocation(inverse);
        const entry: Action = { ...invocation(action), source, inverses: undo ? [undo] : undefined };
        const value = runAction(cx, entry, true);
        syncRestore(cx);
        if (undo) {
            submittedUndos.push({ action: actions.length - 1, source, inverse: undo });
        }
        return value;
    };

    const applyFrame = (cx: CapabilityContext, frame: Frame) => {
        if (frame.gestures || frame.operations) frame.action = actions.length;
        if (frame.operations?.some((op) => "save" in op || "undo" in op)) frame.history = history;
        if (frame.operations?.length === 1 && "undo" in frame.operations[0] && history.length) {
            frame.operations[0] = { restore: history[history.length - 1] };
        }
        const action: Action & FrameInvocation = { id: "script.eval", args: { code, args: frame }, source: "luna.editor" };
        let value: FrameResult | undefined;
        try {
            ({ value } = runAction(cx, action) as { value?: FrameResult });
        } catch (error) {
            console.error("Editor invocation failed", String(error));
            frameFailed();
            throw error;
        }
        if (!value) return;
        history = value.history ?? history.concat(value.added);
        for (const change of value.added) {
            const action = actions[change.action];
            const inverse = { panel: frame.panel, operations: [{ restore: { ...change } }] };
            (action.inverses ??= []).push({ id: "script.eval", args: { code, args: inverse } });
        }
        for (const change of value.saved) {
            for (const inverse of actions[change.action].inverses ?? []) {
                const op = (inverse as FrameInvocation).args.args.operations![0];
                if ("restore" in op && op.restore.order === change.order) {
                    op.restore.saved = change.saved;
                    op.restore.source = change.source;
                }
            }
        }
    };

    const apply = (cx: CapabilityContext, frame: Frame) => {
        const operations = frame.operations;
        if (!submittedUndos.length || !operations?.some((op) => "undo" in op)) {
            applyFrame(cx, frame);
            return;
        }
        let batch: Frame & { operations: Operation[] } = { ...frame, operations: [] };
        for (const op of operations) {
            if ("undo" in op) {
                if (batch.operations.length || batch.gestures) {
                    applyFrame(cx, batch);
                    batch = { panel: frame.panel, operations: [] };
                }
                const entry = submittedUndo();
                if (entry) {
                    try {
                        undoSubmitted(cx);
                        batch.status = "Undid " + entry.source;
                    } catch (error) {
                        batch.status = (error as Error).message;
                    }
                    batch.refresh = true;
                    continue;
                }
            }
            batch.operations.push(op);
        }
        applyFrame(cx, batch);
    };

    return {
        page, submit, undoSubmitted, apply, syncRestore,
        clearFieldEdits() { history = []; },
    };
}

export function unload(cx: UnloadContext): void {
    cx.invoke("script.eval", { code, args: { panel: 0, stop: true } });
}

export function load(): void {
    const selection = component(selectionName, { entity });
    component(noteName, { state: hint(u32, { symbol: true }) });
    component(notesRootName, {}, { flags: ["transient"] });
    const noteArea = component(noteAreaName, { mode: u8, start: array(f32, 2), end: array(f32, 2) },
        { flags: ["transient"] });
    blob(noteText);
    blob(noteContext);
    const viewState = component(gameViewName, { surface: entity, highlighted: entity, tool: u8 });
    let uiSince: number | "restore" = 0;
    let inputSince: number | "restore" = 0;
    let fileSince: number | "restore" = 0;
    let pending: Frame | undefined;
    let tree = "";
    let inspected = 0;
    let inspectedComponents = "";
    let inspectedValues = "";
    let projected = "";
    let catalogVersion: bigint | undefined;

    const actionLog = editorActionLog(() => {
        pending = undefined;
        tree = "";
        inspected = 0;
        projected = "";
        catalogVersion = undefined;
        uiSince = inputSince = fileSince = "restore";
    }, () => { tree = ""; });

    capability({
        id: "editor.actions",
        summary: "Returns a page of editor and game tool invocations in execution order.",
        description: "Start at `offset` (default 0) and read up to `limit` entries (default 32). Use `next` as the next offset. `total` is the number of invocations, also available with `limit` 0.",
        effects: "read_only",
        args: {
            type: "object",
            properties: {
                offset: { type: "integer", minimum: 0 },
                limit: { type: "integer", minimum: 0, maximum: 64 },
            },
        },
    }, actionLog.page);

    capability({
        id: "editor.action.submit",
        title: "Submit editor action",
        summary: "Applies a game tool's capability and records it in the editor action log.",
        description: "`source` names the submitting tool. `action` and optional `inverse` each carry `id` and `args`. The inverse is available from the editor's Undo button.",
        effects: "mutating",
        args: {
            type: "object",
            required: ["source", "action"],
            properties: {
                source: { type: "string" },
                action: { type: "object" },
                inverse: { type: "object" },
            },
        },
    }, actionLog.submit);

    capability({
        id: "editor.action.undo",
        title: "Undo submitted editor action",
        summary: "Applies the inverse of the latest undoable game tool action.",
        description: "The inspector's Undo button also handles newer inspector edits.",
        effects: "mutating",
    }, actionLog.undoSubmitted);

    capability({
        id: "editor.frame",
        summary: "Applies the inspector's queued update at the invoke boundary.",
        effects: "mutating",
    }, (cx) => {
        actionLog.syncRestore(cx);
        const frame = pending;
        pending = undefined;
        if (!frame) return;
        actionLog.apply(cx, frame);
    });

    system({ name: "luna.editor.update", stage: "update", readsAll: true, run(cx) {
        const registry = cx.registry;
        actionLog.syncRestore(registry);
        const panel = registry.query(selection, Name, UiWindow).find((e) => nameOf(registry, e) === panelName);
        const frame: Frame = { panel: panel ?? 0 };
        const input = registry.events(InputEvent, inputSince);
        inputSince = input.next;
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

        if (!panel) {
            actionLog.clearFieldEdits();
            uiSince = registry.events(UiEvent).next;
        } else {
            const selected = registry.get(panel, selection)!.entity;
            if (selected && (frame.rows || !registry.components(selected).length)) frame.select = selected;
            const owner = registry.query(viewState)[0];
            const view = owner ? registry.get(owner, viewState) : undefined;
            const handles = pickHandles(registry);
            const version = registry.get(registry.singleton("luna.core"), Catalog)?.version;
            if (handles && version !== catalogVersion) frame.project = true;
            catalogVersion = version;
            const visible = registry.get(panel, UiCanvas)?.visible !== false;
            if (visible && view?.surface && handles) frame.picked = !!registry.get(view.surface, handles.result);
            if (visible && view?.highlighted && view.highlighted === selected && handles &&
                !registry.get(selected, handles.highlight)) frame.select = selected;
            const parent = view?.surface ? registry.parent(view.surface) : undefined;
            const screen = parent ? registry.get(parent, UiRoot) : undefined;
            const camera = handles && mainCamera(registry, handles.camera);
            const projection = visible && selected && camera && screen ?
                JSON.stringify([screen.size, screen.scale, camera, pose(registry, camera), registry.get(camera, handles!.camera),
                    selected, registry.get(selected, Transform) !== undefined, pose(registry, selected)]) : "";
            if (projection !== projected) frame.project = true;
            projected = projection;
            const currentArea = registry.get(panel, noteArea);
            for (let i = 0; i < input.len; i++) {
                if (input.kind(i) === inputKey && input.code(i) !== 0xffffffff &&
                    (input.flags(i) & (inputPressed | inputRepeat)) === inputPressed) {
                    const key = registry.symbolName(input.code(i));
                    if (key === "F8") {
                        if (visible) frame.hide = true;
                        else frame.show = true;
                    } else if (key === "Escape" && currentArea) frame.noteArea = emptyNoteArea;
                }
            }
            frame.inputChanged = visible && registry.query(ActionSet).some((e) => {
                const set = registry.get(e, ActionSet)!;
                return set.enabled !== 0 && (set.name === 0xffffffff || registry.symbolName(set.name) !== "ui");
            });
            const current = selectionValues(selected);
            if (frame.select === undefined && selected !== inspected) frame.select = selected;
            else if (frame.select === undefined && current.layout !== inspectedComponents) frame.inspect = true;
            else if (frame.select === undefined && current.values !== inspectedValues) frame.refresh = true;
            const native = registry.get(panel, UiWindow)!.force_native;
            const events = registry.events(UiEvent, uiSince);
            uiSince = events.next;
            let tool = view?.tool ?? 0;
            for (let i = 0; i < events.len; i++) {
                const source = events.source(i);
                const kind = registry.symbolName(events.kind(i));
                const onSurface = view && source === view.surface;
                const onHandle = view && source && registry.parent(source) === view.surface;
                if (visible && screen && (onSurface || onHandle) && kind === "input" && input.len) {
                    const at = Number(events.i(i, 1)) - input.seq(0);
                    if (at < 0 || at >= input.len) continue;
                    const area = frame.noteArea ?? currentArea;
                    if (input.kind(at) === inputPointerMoved) {
                        const point = [input.x(at), input.y(at)];
                        if (area?.mode === noteMode.dragging) frame.noteArea = { ...area, end: point };
                        else if (tool) (frame.gestures ??= []).push({ type: "move", point });
                    } else if (input.kind(at) === inputMouseButton && registry.symbolName(input.code(at)) === "Left") {
                        const pressed = !!(input.flags(at) & inputPressed);
                        const origin = registry.get(source, UiGlobal)?.xform ?? [1, 0, 0, 1, 0, 0];
                        const point = [0, 1].map((axis) => (events.f(i, axis) + origin[4 + axis]) * screen.scale);
                        if (pressed && area?.mode === noteMode.armed) {
                            const pixel = point.map(Math.round);
                            frame.noteArea = { mode: noteMode.dragging, start: pixel, end: pixel };
                        } else if (area?.mode === noteMode.dragging) {
                            if (!pressed) {
                                const pixel = point.map(Math.round);
                                const valid = pixel.every((n, i) => n !== area.start[i]);
                                frame.noteArea = valid ?
                                    { ...area, mode: noteMode.ready, end: pixel } :
                                    { ...emptyNoteArea, mode: noteMode.armed };
                            }
                        } else if (pressed) {
                            if (area?.mode === noteMode.ready) frame.noteArea = emptyNoteArea;
                            const handle = onHandle ? tools.indexOf(nameOf(registry, source)?.slice((prefix + "gizmo.").length) ?? "") + 1 : 0;
                            if (handle) {
                                tool = handle;
                                (frame.gestures ??= []).push({ type: "begin", tool, point });
                            } else if (onSurface) {
                                frame.pick = point;
                            }
                        } else if (tool) {
                            (frame.gestures ??= []).push({ type: "end" });
                            tool = 0;
                        }
                    }
                }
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
                if (widget === prefix + "play") frame.hide = true;
                if (widget === prefix + "note_region" && screen) {
                    frame.noteArea = (frame.noteArea ?? currentArea)?.mode ?
                        emptyNoteArea : { ...emptyNoteArea, mode: noteMode.armed };
                }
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
            const area = frame.noteArea ?? currentArea;
            for (let i = 0; (tool || area?.mode === noteMode.dragging) && i < input.len; i++) {
                if (input.kind(i) === inputFocusLost) {
                    if (tool) (frame.gestures ??= []).push({ type: "end" });
                    if (area?.mode === noteMode.dragging) frame.noteArea = { ...emptyNoteArea, mode: noteMode.armed };
                    break;
                }
            }
            inspected = frame.select ?? selected;
            const cache = inspected === selected ? current : selectionValues(inspected);
            inspectedComponents = cache.layout;
            inspectedValues = cache.values;
            if (!frame.rows && frame.select === undefined && frame.forceNative === undefined && !frame.hide &&
                !frame.inspect && !frame.refresh && !frame.operations && !frame.noteArea && !frame.filesChanged && !frame.pick &&
                !frame.picked && !frame.show && !frame.inputChanged && !frame.gestures && !frame.project) return;
        }

        tree = nextTree;
        pending = frame;
        cx.invoke("editor.frame", {});
    } });
}
