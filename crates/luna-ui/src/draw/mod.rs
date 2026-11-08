//! Drawing: each node's `draw` blob becomes primitives in a persistent pool; a walk of every
//! screen root builds the order list (z buckets, nodes behind their parent first), transform
//! entries, clip entries and batches, and publishes them in the renderer's `RenderUi`. Only
//! nodes whose drawing changed are painted again, and only what changed is marked for upload.
//!
//! Nothing happens while the renderer is not running (no `RendererHandle` resource).

mod atlas;
mod cmd;
mod glyphs;
pub(crate) mod paint;
mod svg;
mod tess;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use luna_ecs::{BlobId, ChangeCursor, Component, Entity, Hierarchy, World, component};
use luna_renderer::{
    PrimKind, RenderUi, RendererHandle, UI_BATCH_TEXTURES, UI_NO_TEXTURE, UiBatch, UiBlend, UiClip,
    UiImage, UiXform, unpack_color, xform_flags,
};

pub use cmd::{AxisMode, DRAW_BLOB, DrawList, Gradient};

use crate::*;

/// The blob name of a texture's pixels: RGBA8, sRGB-encoded, straight alpha, rows top to bottom.
pub const PIXELS_BLOB: &str = "luna-ui::pixels";
/// The blob of a material's custom fragment function: the UTF-8 WGSL body of
/// `fn ui_material(f: UiFragment) -> vec4f`. `f.color` is what the default material draws
/// (premultiplied, modulated, not yet clipped); `f.uv` runs 0..1 across the primitive's rect;
/// `f.local`, `f.root` and `f.pixel` are the position in the primitive's space, in root units
/// and in target pixels. The result is premultiplied.
pub const WGSL_BLOB: &str = "luna-ui::wgsl";
/// The blob the renderer's compile error of a material's `wgsl` is written to (UTF-8); empty
/// once it compiles. Nodes using a material that does not compile draw with the default one.
pub const WGSL_ERROR_BLOB: &str = "luna-ui::wgsl_error";
/// The blob name of a texture's SVG source, rasterised at its size when it has no pixels.
pub const SVG_BLOB: &str = "luna-ui::svg";

component! {
    /// A texture resource entity; its pixels are the `pixels` blob (`width * height * 4`
    /// bytes).
    pub struct UiTexture { pub width: u32, pub height: u32 }
}

component! {
    /// A material resource entity, referenced by `UiCanvas::material`: how the node's drawing
    /// blends (`BLEND_*`). Its `wgsl` blob, when it has one, is a custom fragment function.
    #[derive(Default)]
    pub struct UiMaterial { pub blend: u8 }
}

/// `UiMaterial::blend` values (Godot's canvas item blend modes).
pub const BLEND_MIX: u8 = 0;
pub const BLEND_ADD: u8 = 1;
pub const BLEND_SUB: u8 = 2;
pub const BLEND_MUL: u8 = 3;
pub const BLEND_PREMULT_ALPHA: u8 = 4;
pub const BLEND_DISABLED: u8 = 5;

/// `UiCanvas::texture_filter` values; 0 inherits the parent's (the root's is linear).
pub const FILTER_NEAREST: u8 = 1;
pub const FILTER_LINEAR: u8 = 2;
/// `UiCanvas::texture_repeat` values; 0 inherits the parent's (the root's is disabled).
pub const REPEAT_DISABLED: u8 = 1;
pub const REPEAT_ENABLED: u8 = 2;
pub const REPEAT_MIRROR: u8 = 3;

/// What the draw system did in the last frame (World resource).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiDrawStats {
    /// Nodes whose primitives were rebuilt.
    pub painted_nodes: u32,
    /// Nodes in the order lists.
    pub drawn_nodes: u32,
    /// Primitives in the order lists.
    pub primitives: u32,
    pub batches: u32,
    pub atlas_pages: u32,
    pub loose_textures: u32,
}

/// Sets `e`'s custom drawing; returns false when `e` does not exist.
pub fn set_draw(world: &mut World, e: Entity, list: &DrawList) -> bool {
    let id = world.register_blob(DRAW_BLOB);
    world.set_blob(e, id, list.to_bytes())
}

/// Sets material `e`'s custom fragment function (see [`WGSL_BLOB`]); returns false when `e`
/// does not exist.
pub fn set_wgsl(world: &mut World, e: Entity, body: &str) -> bool {
    let id = world.register_blob(WGSL_BLOB);
    world.set_blob(e, id, body.as_bytes())
}

/// Spawns a texture entity holding `rgba` (`width * height * 4` bytes).
pub fn spawn_texture(world: &mut World, width: u32, height: u32, rgba: Vec<u8>) -> Entity {
    let id = world.register_blob(PIXELS_BLOB);
    let e = world.spawn((UiTexture { width, height },));
    world.set_blob(e, id, rgba);
    e
}

pub(crate) fn register(world: &mut World) {
    world.register::<UiTexture>();
    world.register::<UiMaterial>();
    world.register_blob(DRAW_BLOB);
    world.register_blob(PIXELS_BLOB);
    world.register_blob(WGSL_BLOB);
    world.register_blob(WGSL_ERROR_BLOB);
    world.register_blob(SVG_BLOB);
}

/// A node's runs in the primitive pool and the transform entries.
struct Run {
    prims: u32,
    prim_cap: u32,
    count: u32,
    xforms: u32,
    xform_cap: u32,
    customs: Vec<[f32; 6]>,
    textures: Vec<Entity>,
}

/// Runs given back, by start and length; reused first fit.
#[derive(Default)]
struct Free(Vec<(u32, u32)>);

impl Free {
    fn alloc(&mut self, len: u32, pool: &mut u32) -> u32 {
        if let Some(i) = self.0.iter().position(|&(_, l)| l >= len) {
            let (start, l) = self.0[i];
            if l == len {
                self.0.swap_remove(i);
            } else {
                self.0[i] = (start + len, l - len);
            }
            return start;
        }
        // shortcut: freed runs are never merged; coalesce them if pools fragment.
        *pool += len;
        *pool - len
    }
}

/// The draw system's memory.
pub(crate) struct Draw {
    draw: BlobId,
    pixels: BlobId,
    wgsl: BlobId,
    wgsl_error: BlobId,
    /// Materials given a compile error.
    failed: BTreeSet<Entity>,
    draw_log: ChangeCursor,
    /// Nodes whose resolved theme items changed.
    style_log: ChangeCursor,
    pixels_log: ChangeCursor,
    texture_log: ChangeCursor,
    /// Style box components: nodes drawing a changed box are painted again.
    box_logs: Vec<ChangeCursor>,
    /// Components the walk reads.
    walk_logs: Vec<ChangeCursor>,
    runs: HashMap<Entity, Run>,
    free_prims: Free,
    free_xforms: Free,
    textures: atlas::Textures,
    /// Texture entity → nodes drawing with it.
    users: HashMap<Entity, BTreeSet<Entity>>,
    /// Nodes in the order lists of the last walk.
    drawn: u32,
    ready: bool,
    glyphs: glyphs::Glyphs,
    /// What repaints one label: its text or settings, …
    label_logs: Vec<ChangeCursor>,
    /// … its width or direction (a label that only moved keeps its primitives), …
    geometry_logs: Vec<ChangeCursor>,
    /// … and every label (fonts, translations, locale, root scale).
    text_logs: Vec<ChangeCursor>,
}

fn changed<C: Component>(world: &mut World) -> ChangeCursor {
    let id = world.register::<C>();
    world.track_changes(id)
}

impl Draw {
    pub fn new(world: &mut World) -> Self {
        register(world);
        let (draw, pixels) = (
            world.register_blob(DRAW_BLOB),
            world.register_blob(PIXELS_BLOB),
        );
        let (wgsl, wgsl_error) = (
            world.register_blob(WGSL_BLOB),
            world.register_blob(WGSL_ERROR_BLOB),
        );
        Draw {
            draw,
            pixels,
            wgsl,
            wgsl_error,
            failed: BTreeSet::new(),
            draw_log: world.track_blob_changes(draw),
            style_log: {
                let id = world.register_blob(crate::style::RESOLVED_BLOB);
                world.track_blob_changes(id)
            },
            pixels_log: world.track_blob_changes(pixels),
            texture_log: changed::<UiTexture>(world),
            box_logs: vec![
                changed::<crate::style::UiStyleBoxEmpty>(world),
                changed::<crate::style::UiStyleBoxFlat>(world),
                changed::<crate::style::UiStyleBoxTexture>(world),
                changed::<crate::style::UiStyleBoxLine>(world),
            ],
            walk_logs: vec![
                changed::<UiNode>(world),
                changed::<Hierarchy>(world),
                changed::<UiCanvas>(world),
                changed::<UiGlobal>(world),
                changed::<UiModulate>(world),
                changed::<UiRoot>(world),
                changed::<UiRect>(world),
                changed::<UiMaterial>(world),
                changed::<UiSettings>(world),
                world.track_blob_changes(wgsl),
            ],
            runs: HashMap::new(),
            free_prims: Free::default(),
            free_xforms: Free::default(),
            textures: atlas::Textures::default(),
            users: HashMap::new(),
            drawn: 0,
            ready: false,
            glyphs: glyphs::Glyphs::new(),
            label_logs: {
                let text = world.register_blob(text::TEXT_BLOB);
                let stops = world.register_blob(text::TAB_STOPS_BLOB);
                vec![
                    changed::<text::UiLabel>(world),
                    world.track_blob_changes(text),
                    world.track_blob_changes(stops),
                ]
            },
            geometry_logs: vec![
                changed::<UiRect>(world),
                changed::<UiGlobal>(world),
                changed::<widgets::visuals::UiPanel>(world),
                changed::<widgets::visuals::UiColorRect>(world),
                changed::<widgets::visuals::UiReferenceRect>(world),
                changed::<widgets::visuals::UiSeparator>(world),
                changed::<widgets::visuals::UiNinePatch>(world),
                changed::<widgets::visuals::UiTextureRect>(world),
            ],
            text_logs: {
                let mut logs = vec![
                    changed::<text::UiLabelSettings>(world),
                    changed::<text::UiFont>(world),
                    changed::<text::UiTranslation>(world),
                    changed::<UiSettings>(world),
                    changed::<UiRoot>(world),
                ];
                for name in [
                    text::FONT_DATA_BLOB,
                    text::FALLBACKS_BLOB,
                    text::SCRIPTS_BLOB,
                    text::VARIATIONS_BLOB,
                    text::FEATURES_BLOB,
                    text::TRANSLATIONS_BLOB,
                    text::STACKED_OUTLINES_BLOB,
                    text::STACKED_SHADOWS_BLOB,
                    text::FONT_PAGES_BLOB,
                ] {
                    let id = world.register_blob(name);
                    logs.push(world.track_blob_changes(id));
                }
                logs
            },
        }
    }

    pub fn run(&mut self, world: &mut World) {
        if world.resource::<RendererHandle>().is_none() {
            self.ready = false;
            return;
        }
        let mut ui = world.remove_resource::<RenderUi>().unwrap_or_default();
        self.report(world, &ui);
        let mut missed = false;
        let mut read = |world: &World, c: &mut ChangeCursor| match world.read_changes(c) {
            Some(v) => v.to_vec(),
            None => {
                missed = true;
                vec![]
            }
        };
        let mut drawn: BTreeSet<Entity> = read(world, &mut self.draw_log).into_iter().collect();
        drawn.extend(read(world, &mut self.style_log));
        let mut textures: BTreeSet<Entity> =
            read(world, &mut self.pixels_log).into_iter().collect();
        textures.extend(read(world, &mut self.texture_log));
        let mut boxes = vec![];
        for c in &mut self.box_logs {
            boxes.extend(read(world, c));
        }
        let mut walk = false;
        for c in &mut self.walk_logs {
            walk |= !read(world, c).is_empty();
        }
        let mut labels: BTreeSet<Entity> = BTreeSet::new();
        for c in &mut self.label_logs {
            labels.extend(read(world, c));
        }
        for c in &mut self.geometry_logs {
            let moved = read(world, c);
            // shortcut: a panel paints again when it only moves too; compare its painted size
            // when panels are many.
            let panel = |e: &Entity| {
                world.get::<UiPanelBox>(*e).is_some() || widgets::visuals::draws(world, *e)
            };
            drawn.extend(moved.iter().copied().filter(panel));
            let label = |e: Entity| world.get::<text::UiLabel>(e).is_some();
            let moved = moved.into_iter();
            labels.extend(moved.filter(|&e| label(e) && self.glyphs.reshaped(world, e)));
        }
        let mut all_labels = false;
        for c in &mut self.text_logs {
            all_labels |= !read(world, c).is_empty();
        }
        let full = !self.ready || missed;
        if full || all_labels {
            labels = text_nodes(world);
        }
        // Former labels too: painting a node that is gone frees its primitives.
        drawn.extend(
            labels
                .into_iter()
                .filter(|&e| world.get::<text::UiLabel>(e).is_some() || self.glyphs.was_painted(e)),
        );
        self.glyphs.next_frame();
        if full {
            self.reset(&mut ui);
            let mut nodes = vec![];
            world
                .query::<(Entity, &UiNode)>()
                .for_each(world, |(e, _)| nodes.push(e));
            drawn.extend(nodes.into_iter().filter(|&e| {
                world.blob(e, self.draw).is_some()
                    || world.get::<UiPanelBox>(e).is_some()
                    || widgets::visuals::draws(world, e)
            }));
            textures.clear();
        }
        for t in textures {
            if self.textures.get(t).is_none() {
                continue;
            }
            let image = image(world, t, self.pixels);
            if self.textures.place(t, image, &mut ui).is_some() {
                drawn.extend(self.users.get(&t).into_iter().flatten().copied());
            }
        }
        for b in boxes {
            drawn.extend(self.users.get(&b).into_iter().flatten().copied());
        }
        for &e in &drawn {
            self.paint(world, e, &mut ui);
        }
        if self.glyphs.upload(&mut ui) {
            // A glyph page was cleared: labels drawn from it before draw again.
            let labels = text_nodes(world);
            for &e in &labels {
                self.paint(world, e, &mut ui);
            }
            self.glyphs.upload(&mut ui);
            drawn.extend(labels);
        }
        if full || walk || !drawn.is_empty() {
            self.walk(world, &mut ui);
        }
        if full {
            ui.changes.prims = std::iter::once(0..ui.prims.len() as u32).collect();
            ui.changes.xforms = std::iter::once(0..ui.xforms.len() as u32).collect();
            (ui.changes.clips, ui.changes.order) = (true, true);
        }
        let (pages, loose) = self.textures.counts();
        world.insert_resource(UiDrawStats {
            painted_nodes: drawn.len() as u32,
            drawn_nodes: self.drawn,
            primitives: ui.order.len() as u32,
            batches: ui.batches.len() as u32,
            atlas_pages: pages as u32,
            loose_textures: loose as u32,
        });
        world.insert_resource(ui);
        self.ready = true;
    }

    /// Copies the renderer's compile errors onto the material entities.
    fn report(&mut self, world: &mut World, ui: &RenderUi) {
        for (&bits, error) in &ui.material_errors {
            let Some(m) = Entity::from_bits(bits) else {
                continue;
            };
            if world.blob(m, self.wgsl_error) != Some(error.as_bytes()) {
                log::warn!(
                    "UI material {bits} does not compile; its nodes draw with the default material: {error}"
                );
                world.set_blob(m, self.wgsl_error, error.as_bytes());
                self.failed.insert(m);
            }
        }
        let id = self.wgsl_error;
        self.failed.retain(|m| {
            let failed = ui.material_errors.contains_key(&m.to_bits());
            if !failed {
                world.set_blob(*m, id, Vec::new());
            }
            failed
        });
    }

    fn reset(&mut self, ui: &mut RenderUi) {
        self.runs.clear();
        self.free_prims = Free::default();
        self.free_xforms = Free::default();
        self.textures = atlas::Textures::default();
        self.glyphs = glyphs::Glyphs::new();
        self.users.clear();
        *ui = RenderUi {
            stats: ui.stats,
            material_errors: std::mem::take(&mut ui.material_errors),
            ..RenderUi::default()
        };
    }

    fn free(&mut self, e: Entity) {
        if let Some(run) = self.runs.remove(&e) {
            self.free_prims.0.push((run.prims, run.prim_cap));
            self.free_xforms.0.push((run.xforms, run.xform_cap));
            for t in run.textures {
                if let Some(u) = self.users.get_mut(&t) {
                    u.remove(&e);
                }
            }
        }
    }

    /// Rebuilds `e`'s primitives from its `draw` blob.
    fn paint(&mut self, world: &World, e: Entity, ui: &mut RenderUi) {
        let blob = world
            .get::<UiNode>(e)
            .and_then(|_| world.blob(e, self.draw))
            .unwrap_or(&[]);
        // A panel's or label's box and a static visual draw first, then the label's text,
        // then the node's own drawing.
        let behind = [
            layout::arrangers::panel::drawing(world, e),
            widgets::visuals::drawing(world, e),
            widgets::label::drawing(world, e),
        ]
        .concat();
        let ids = &mut self.textures;
        let (text, bitmaps) = self.glyphs.paint(world, e, &mut || ids.id(), ui);
        let pixels = self.pixels;
        let textures = &mut self.textures;
        let mut place = |t: Entity| {
            if textures.get(t).is_none() {
                textures.place(t, image(world, t, pixels), ui);
            }
            textures.get(t)
        };
        let boxes = paint::paint(&behind, world, &mut place);
        let bytes = [bitmaps.to_bytes(), blob.to_vec()].concat();
        let mut painted = paint::paint(&bytes, world, &mut place);
        // Boxes and visuals set no transforms, so their primitives keep the node's own entry.
        painted
            .prims
            .splice(0..0, boxes.prims.into_iter().chain(text));
        painted.textures.extend(boxes.textures);
        let old = self.runs.get(&e).map(|r| (r.prim_cap, r.xform_cap));
        let n = painted.prims.len() as u32;
        let x = painted.customs.len() as u32 + 1;
        let fits = old.is_some_and(|(p, xf)| n <= p && x <= xf);
        if n == 0 || !fits {
            self.free(e);
        }
        for t in &painted.textures {
            self.users.entry(*t).or_default().insert(e);
        }
        if n == 0 {
            return;
        }
        if !fits {
            let mut len = ui.prims.len() as u32;
            let prims = self.free_prims.alloc(n, &mut len);
            ui.prims.resize(len as usize, Default::default());
            let mut len = ui.xforms.len() as u32;
            let xforms = self.free_xforms.alloc(x, &mut len);
            ui.xforms.resize(len as usize, UiXform::default());
            self.runs.insert(
                e,
                Run {
                    prims,
                    prim_cap: n,
                    count: 0,
                    xforms,
                    xform_cap: x,
                    customs: vec![],
                    textures: vec![],
                },
            );
        }
        let run = self.runs.get_mut(&e).unwrap();
        for (i, mut p) in painted.prims.into_iter().enumerate() {
            p.xform += run.xforms;
            ui.prims[run.prims as usize + i] = p;
        }
        run.count = n;
        run.customs = painted.customs;
        for t in std::mem::replace(&mut run.textures, painted.textures) {
            if !run.textures.contains(&t)
                && let Some(u) = self.users.get_mut(&t)
            {
                u.remove(&e);
            }
        }
        ui.changes.prims.push(run.prims..run.prims + n);
    }

    /// Rebuilds the order lists, transform and clip entries and batches of every screen and
    /// window root, marking what differs from before.
    fn walk(&mut self, world: &mut World, ui: &mut RenderUi) {
        let snap = all::<UiSettings>(world)
            .first()
            .is_none_or(|(_, s)| s.snap_controls_to_pixels);
        let mut roots: Vec<(i32, u64, Entity, f32)> = all::<UiRoot>(world)
            .into_iter()
            .filter(|(e, r)| {
                matches!(r.kind, ROOT_SCREEN | ROOT_WINDOW)
                    && world.get::<UiNode>(*e).is_some()
                    && tree::parent(world, *e).is_none()
            })
            .map(|(e, r)| {
                (
                    r.layer,
                    e.to_bits(),
                    e,
                    if r.scale > 0.0 { r.scale } else { 1.0 },
                )
            })
            .collect();
        roots.sort_by_key(|r| (r.0, r.1));
        let mut w = Walk {
            world,
            runs: &self.runs,
            ui,
            wgsl: self.wgsl,
            materials: BTreeMap::new(),
            clips: vec![UiClip::default()],
            aabbs: vec![None],
            dirty: vec![],
            items: vec![],
            snap,
            scale: 1.0,
        };
        let (mut order, mut batches) = (vec![], vec![]);
        self.drawn = 0;
        for &(_, _, root, scale) in &roots {
            w.scale = scale;
            w.items.clear();
            let inherit = Inherit {
                nearest: false,
                repeat: 0,
                clip: 0,
            };
            w.visit(root, inherit);
            // Stable: within a z bucket, tree order stays.
            w.items.sort_by_key(|i| i.0);
            self.drawn += w.items.len() as u32;
            batch(&w.items, w.runs, w.ui, scale, &mut order, &mut batches);
        }
        let (clips, dirty, materials) = (w.clips, w.dirty, w.materials);
        if ui.materials != materials {
            ui.materials = materials;
        }
        if ui.clips != clips {
            ui.clips = clips;
            ui.changes.clips = true;
        }
        if ui.order != order || ui.batches != batches {
            (ui.order, ui.batches) = (order, batches);
            ui.changes.order = true;
        }
        ui.changes.xforms.extend(ranges(dirty));
    }
}

/// Label nodes.
fn text_nodes(world: &mut World) -> BTreeSet<Entity> {
    let mut out = BTreeSet::new();
    world
        .query::<(Entity, &text::UiLabel, &UiNode)>()
        .for_each(world, |(e, _, _)| {
            out.insert(e);
        });
    out
}

/// The pixels of texture entity `t`, when it is one and its blob holds them all.
fn image(world: &World, t: Entity, pixels: BlobId) -> Option<UiImage> {
    let tex = world.get::<UiTexture>(t)?;
    let svg = world.blob_id(SVG_BLOB).and_then(|id| world.blob(t, id));
    if let (None, Some(svg)) = (world.blob(t, pixels), svg) {
        return svg::rasterize(svg, tex.width, tex.height);
    }
    let rgba = world.blob(t, pixels)?;
    if tex.width == 0 || tex.height == 0 || rgba.len() != (tex.width * tex.height * 4) as usize {
        log::warn!(
            "texture {} has {} bytes of pixels for {} x {}; it is not drawn",
            t.to_bits(),
            rgba.len(),
            tex.width,
            tex.height
        );
        return None;
    }
    Some(UiImage {
        width: tex.width,
        height: tex.height,
        rgba: rgba.to_vec(),
    })
}

/// Sorted indices merged into runs.
fn ranges(mut indices: Vec<u32>) -> Vec<Range<u32>> {
    indices.sort_unstable();
    let mut out: Vec<Range<u32>> = vec![];
    for i in indices {
        match out.last_mut() {
            Some(r) if r.end >= i => r.end = r.end.max(i + 1),
            _ => out.push(i..i + 1),
        }
    }
    out
}

#[derive(Clone, Copy)]
struct Inherit {
    nearest: bool,
    repeat: u32,
    clip: u32,
}

struct Walk<'a> {
    world: &'a World,
    runs: &'a HashMap<Entity, Run>,
    ui: &'a mut RenderUi,
    wgsl: BlobId,
    /// The custom materials the drawn nodes use.
    materials: BTreeMap<u64, String>,
    clips: Vec<UiClip>,
    /// Root-space bounds of the axis-aligned clip entries.
    aabbs: Vec<Option<[f32; 4]>>,
    /// Transform entries written with new values.
    dirty: Vec<u32>,
    /// (z, node, blend, custom material) in draw order within each z.
    items: Vec<(i32, Entity, UiBlend, Option<u64>)>,
    snap: bool,
    scale: f32,
}

/// Godot's canvas item z range.
const Z_RANGE: i32 = 4096;
/// Nodes whose accumulated alpha is below this are not drawn, nor their children (Godot).
const MIN_ALPHA: f32 = 0.007;

impl Walk<'_> {
    fn visit(&mut self, e: Entity, inherit: Inherit) {
        let world = self.world;
        let canvas = world.get::<UiCanvas>(e).copied().unwrap_or_default();
        let g = world.get::<UiGlobal>(e).copied().unwrap_or_default();
        if !canvas.visible || g.modulate[3] < MIN_ALPHA {
            return;
        }
        let mut here = Inherit {
            nearest: match canvas.texture_filter {
                0 => inherit.nearest,
                f => f % 2 == 1,
            },
            repeat: match canvas.texture_repeat {
                0 => inherit.repeat,
                REPEAT_ENABLED => 1,
                REPEAT_MIRROR => 2,
                _ => 0,
            },
            clip: inherit.clip,
        };
        let clip_text = world.get::<text::UiLabel>(e).is_some_and(|l| l.clip_text);
        if canvas.clip_contents || clip_text {
            let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
            match self.clip(g.xform, size, inherit.clip) {
                Some(c) => here.clip = c,
                None => return,
            }
        }
        let blend = canvas
            .material
            .and_then(|m| world.get::<UiMaterial>(m))
            .map_or(UiBlend::Mix, |m| match m.blend {
                BLEND_ADD => UiBlend::Add,
                BLEND_SUB => UiBlend::Subtract,
                BLEND_MUL => UiBlend::Multiply,
                BLEND_PREMULT_ALPHA => UiBlend::PremultipliedAlpha,
                BLEND_DISABLED => UiBlend::Disabled,
                _ => UiBlend::Mix,
            });
        let custom = canvas.material.and_then(|m| {
            let body = world.blob(m, self.wgsl)?;
            self.materials
                .entry(m.to_bits())
                .or_insert_with(|| String::from_utf8_lossy(body).into_owned());
            Some(m.to_bits())
        });
        let drawn = self.runs.get(&e).is_some_and(|r| r.count > 0);
        if drawn {
            self.entries(e, g, here, blend);
        }
        let behind = |c: &Entity| {
            world
                .get::<UiCanvas>(*c)
                .is_some_and(|c| c.show_behind_parent)
        };
        let children = tree::children(world, e);
        for &c in children.iter().filter(|c| behind(c)) {
            self.visit(c, here);
        }
        if drawn {
            self.items
                .push((g.z.clamp(-Z_RANGE, Z_RANGE), e, blend, custom));
        }
        for &c in children.iter().filter(|c| !behind(c)) {
            self.visit(c, here);
        }
    }

    /// Writes `e`'s transform entries: its own, then one per custom transform.
    fn entries(&mut self, e: Entity, g: UiGlobal, here: Inherit, blend: UiBlend) {
        let run = &self.runs[&e];
        let mut x = g.xform;
        if self.snap && x[1] == 0.0 && x[2] == 0.0 {
            x[4] = (x[4] * self.scale).round() / self.scale;
            x[5] = (x[5] * self.scale).round() / self.scale;
        }
        let own = self
            .world
            .get::<UiModulate>(e)
            .map_or([1.0; 4], |m| m.self_color);
        let flags = u32::from(here.nearest)
            | here.repeat << xform_flags::REPEAT_SHIFT
            | (blend as u32) << xform_flags::BLEND_SHIFT;
        for k in 0..=run.customs.len() {
            let m = if k == 0 {
                x
            } else {
                layout::mul(&x, &run.customs[k - 1])
            };
            let entry = UiXform {
                axes: [m[0], m[1], m[2], m[3]],
                origin: [m[4], m[5]],
                flags,
                clip: here.clip,
                modulate: std::array::from_fn(|i| g.modulate[i] * own[i]),
            };
            let at = (run.xforms + k as u32) as usize;
            if self.ui.xforms[at] != entry {
                self.ui.xforms[at] = entry;
                self.dirty.push(at as u32);
            }
        }
    }

    /// A clip entry for the rect (0, 0, `size`) under transform `x`, inside `parent`; `None`
    /// when less than half a pixel of it is left (nothing in it is drawn). Nested axis-aligned
    /// clips merge into one entry.
    fn clip(&mut self, x: [f32; 6], size: [f32; 2], parent: u32) -> Option<u32> {
        let scale = self.scale;
        let entry = if x[1] == 0.0 && x[2] == 0.0 && x[0] > 0.0 && x[3] > 0.0 {
            let mut r = [x[4], x[5], x[4] + size[0] * x[0], x[5] + size[1] * x[3]];
            let mut up = parent;
            if let Some(p) = self.aabbs[parent as usize] {
                r = [
                    r[0].max(p[0]),
                    r[1].max(p[1]),
                    r[2].min(p[2]),
                    r[3].min(p[3]),
                ];
                up = self.clips[parent as usize].parent;
            }
            if (r[2] - r[0]) * scale < 0.5 || (r[3] - r[1]) * scale < 0.5 {
                return None;
            }
            self.aabbs.push(Some(r));
            UiClip {
                axes: [1.0, 0.0, 0.0, 1.0],
                origin: [-r[0], -r[1]],
                size: [r[2] - r[0], r[3] - r[1]],
                parent: up,
                px_per_unit: scale,
                ..UiClip::default()
            }
        } else {
            let det = x[0] * x[3] - x[1] * x[2];
            let ppu = scale * det.abs().sqrt();
            if det == 0.0 || size[0] * ppu < 0.5 || size[1] * ppu < 0.5 {
                return None;
            }
            let axes = [x[3] / det, -x[1] / det, -x[2] / det, x[0] / det];
            self.aabbs.push(None);
            UiClip {
                axes,
                origin: [
                    -(axes[0] * x[4] + axes[2] * x[5]),
                    -(axes[1] * x[4] + axes[3] * x[5]),
                ],
                size,
                parent,
                px_per_unit: ppu,
                ..UiClip::default()
            }
        };
        self.clips.push(entry);
        Some(self.clips.len() as u32 - 1)
    }
}

/// Appends a root's order entries and batches: a batch breaks on a blend mode change, a custom
/// material change, an LCD text colour change, or a texture that does not fit its texture group.
fn batch(
    items: &[(i32, Entity, UiBlend, Option<u64>)],
    runs: &HashMap<Entity, Run>,
    ui: &RenderUi,
    scale: f32,
    order: &mut Vec<u32>,
    batches: &mut Vec<UiBatch>,
) {
    let start = batches.len();
    for &(_, e, node_blend, node_material) in items {
        let run = &runs[&e];
        for i in run.prims..run.prims + run.count {
            let p = &ui.prims[i as usize];
            // Subpixel glyphs draw with their own blend and no custom material.
            let (blend, constant, material) = if p.kind_flags & 0xff == PrimKind::GlyphLcd as u32 {
                let c = unpack_color(p.c0);
                let m = ui.xforms[p.xform as usize].modulate;
                (UiBlend::Lcd, std::array::from_fn(|k| c[k] * m[k]), None)
            } else {
                (node_blend, [0.0; 4], node_material)
            };
            let fits = |b: &UiBatch| {
                p.texture == UI_NO_TEXTURE
                    || b.textures.contains(&p.texture)
                    || b.textures.contains(&UI_NO_TEXTURE)
            };
            let current = batches[start..].last().filter(|b| {
                b.blend == blend && b.constant == constant && b.material == material && fits(b)
            });
            if current.is_none() {
                batches.push(UiBatch {
                    first: order.len() as u32,
                    count: 0,
                    blend,
                    constant,
                    textures: [UI_NO_TEXTURE; UI_BATCH_TEXTURES],
                    scale,
                    material,
                });
            }
            let b = batches.last_mut().unwrap();
            if p.texture != UI_NO_TEXTURE && !b.textures.contains(&p.texture) {
                let slot = b.textures.iter().position(|&t| t == UI_NO_TEXTURE).unwrap();
                b.textures[slot] = p.texture;
            }
            b.count += 1;
            order.push(i);
        }
    }
}
