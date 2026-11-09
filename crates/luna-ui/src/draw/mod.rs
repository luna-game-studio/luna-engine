//! Drawing: each node's `draw` blob becomes primitives in a persistent pool per root; a walk of
//! every screen and window root, and every offscreen root with a target, builds its order list
//! (z buckets, nodes behind their parent first, `clip_children` layers), transform entries, clip
//! entries and batches, and publishes them on the root as the
//! renderer's `UiDrawList` with its blobs. Only nodes whose drawing changed are painted again,
//! and each publish lists what changed so the renderer uploads only that. Textures are published
//! as `UiDrawTexture` entities.
//!
//! Nothing happens while the renderer is not running (no `RendererHandle` resource).

mod atlas;
mod cmd;
mod glyphs;
pub(crate) mod paint;
mod patch;
mod svg;
mod target;
mod tess;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

use luna_ecs::{BlobId, ChangeCursor, Component, Entity, Hierarchy, World, component};
use luna_renderer::{
    GpuTexture, PrimKind, UI_BATCH_TEXTURES, UI_CHANGES_BLOB, UI_LAYER_TEXTURE, UI_LIST_BLOBS,
    UI_NO_TEXTURE, UI_WRITTEN_BLOB, UiBatch, UiBlend, UiClip, UiDrawList, UiDrawTarget,
    UiDrawTexture, UiPrim, UiRange, UiXform, ui_buffer, unpack_color, xform_flags,
};

pub use cmd::{AxisMode, DRAW_BLOB, DrawList, Gradient};
pub use target::{
    CLIP_CHILDREN_AND_DRAW, CLIP_CHILDREN_DISABLED, CLIP_CHILDREN_ONLY, DEFAULT_CLEAR,
    spawn_offscreen_root,
};

use crate::*;

/// The blob name of a texture's pixels: RGBA8, sRGB-encoded, straight alpha, rows top to bottom.
pub const PIXELS_BLOB: &str = "luna-ui::pixels";
/// The blob of a material's custom fragment function: the UTF-8 WGSL body of
/// `fn ui_material(f: UiFragment) -> vec4f`. `f.color` is what the default material draws
/// (premultiplied, modulated, not yet clipped); `f.uv` runs 0..1 across the primitive's rect;
/// `f.local`, `f.root` and `f.pixel` are the position in the primitive's space, in root units
/// and in target pixels. The result is premultiplied.
pub const WGSL_BLOB: &str = luna_renderer::UI_WGSL_BLOB;
/// The blob the renderer writes a material's compile error to (UTF-8); empty once it compiles.
/// Nodes using a material that does not compile draw with the default one.
pub const WGSL_ERROR_BLOB: &str = luna_renderer::ERROR_BLOB;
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

pub(crate) static DRAW_STATS: luna_app::Slot<UiDrawStats> = luna_app::Slot::new();

/// What the draw system did in the last frame ([`crate::draw_stats`]).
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
    world.register_blob(SVG_BLOB);
}

/// Takes every published draw list off its root and despawns the published textures.
pub(crate) fn unpublish(world: &mut World) {
    for (e, _) in all::<UiDrawList>(world) {
        unpublish_root(world, e);
    }
    for (e, _) in all::<UiDrawTexture>(world) {
        world.despawn(e);
    }
}

fn unpublish_root(world: &mut World, e: Entity) {
    world.remove::<UiDrawList>(e);
    for name in UI_LIST_BLOBS.into_iter().chain([UI_CHANGES_BLOB]) {
        let id = world.register_blob(name);
        world.remove_blob(e, id);
    }
}

/// An RGBA8 image (sRGB-encoded, straight alpha), rows top to bottom.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UiImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The textures primitives sample, by id, and what was written in them since the last publish.
#[derive(Default)]
pub(crate) struct Images {
    pub textures: BTreeMap<u32, UiImage>,
    /// Texture ids and the rectangles (x, y, width, height) written in them.
    pub written: Vec<(u32, [u32; 4])>,
    /// Render targets drawn as textures, by id: the `GpuTexture` entity and its size.
    pub targets: BTreeMap<u32, (Entity, [u32; 2])>,
    /// The `UiDrawTexture` entity publishing each texture.
    entities: BTreeMap<u32, Entity>,
}

/// One root's primitives and transform entries, slot-allocated per node, and its clip entries,
/// order list and batches as last published.
#[derive(Default)]
struct Pool {
    prims: Vec<UiPrim>,
    xforms: Vec<UiXform>,
    free_prims: Free,
    free_xforms: Free,
    /// Nodes with a run here.
    runs: u32,
    clips: Vec<UiClip>,
    order: Vec<u32>,
    batches: Vec<UiBatch>,
    /// What changed since the last publish.
    changes: Vec<UiRange>,
    /// The nodes the last walk visited, in visiting order, the root-space bounds of its
    /// axis-aligned clip entries and where the root's list started on the screen.
    seen: Vec<Seen>,
    aabbs: Vec<Option<[f32; 4]>>,
    origin: [f32; 2],
    /// Where each visited node is in `seen`, built when first needed after a walk.
    at: Option<luna_ecs::EntityMap<u32>>,
}

/// A node as the last walk visited it.
#[derive(Clone, Copy)]
struct Seen {
    e: Entity,
    z: i32,
    /// Its transform entries' flags and clip.
    flags: u32,
    clip: u32,
    /// The clip it is inside and the one it made (`NO_CLIP`: none).
    parent_clip: u32,
    own_clip: u32,
    /// Not drawn, nor its children: hidden or transparent (which only a walk changes), or
    /// clipped away.
    hidden: bool,
    culled: bool,
    /// One past the last node of its subtree in `seen`.
    end: u32,
}

const NO_CLIP: u32 = u32::MAX;

impl Pool {
    fn change(&mut self, buffer: u32, r: Range<u32>) {
        self.changes.push(UiRange {
            buffer,
            start: r.start,
            end: r.end,
        });
    }
}

/// A node's runs in its root's primitive pool and transform entries.
struct Run {
    /// The root whose pool holds the runs.
    root: Entity,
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
    /// The blobs a draw list is published in, by `ui_buffer`, and its changes.
    lists: [BlobId; 5],
    changes: BlobId,
    /// The blobs a texture is published in.
    texels: BlobId,
    written: BlobId,
    draw_log: ChangeCursor,
    /// Nodes whose resolved theme items changed.
    style_log: ChangeCursor,
    pixels_log: ChangeCursor,
    texture_log: ChangeCursor,
    target_log: ChangeCursor,
    /// Style box components: nodes drawing a changed box are painted again.
    box_logs: Vec<ChangeCursor>,
    /// Components the walk reads.
    walk_logs: Vec<ChangeCursor>,
    runs: luna_ecs::EntityMap<Run>,
    /// By root (the top of a node's tree, drawn or not).
    pools: luna_ecs::EntityMap<Pool>,
    /// The roots whose draw lists are published.
    published: BTreeSet<Entity>,
    textures: atlas::Textures,
    images: Images,
    /// Texture entity → nodes drawing with it.
    users: luna_ecs::EntityMap<BTreeSet<Entity>>,
    /// Nodes, primitives and batches in the order lists of the last walk.
    drawn: u32,
    primitives: u32,
    batches: u32,
    ready: bool,
    glyphs: glyphs::Glyphs,
    /// What repaints one label: its text or settings, …
    label_logs: Vec<ChangeCursor>,
    /// … its width or direction (a label that only moved keeps its primitives), …
    geometry_logs: Vec<ChangeCursor>,
    /// … and every label (fonts, translations, locale, root scale).
    text_logs: Vec<ChangeCursor>,
    root_log: ChangeCursor,
    /// The scale each root's text was drawn at: resizing a root keeps its text.
    scales: HashMap<Entity, f32>,
    /// Nodes whose drawing follows their size only through their rect: drawn again at a new
    /// size without being painted.
    relocs: luna_ecs::EntityMap<Reloc>,
    /// The roots the last walk drew (root, layer, scale) and whether it snapped to pixels.
    walked: Vec<(Entity, i32, f32)>,
    snapped: bool,
    /// Whether this frame's painting changed what a walk orders or batches: a node's runs or
    /// count, or a primitive's texture or kind.
    reshaped: bool,
}

/// The first geometry logs: a node's rect and global transform.
const RECT_LOGS: usize = 2;

/// How a node whose drawing follows its size only through its rect is drawn at another size:
/// style boxes over its whole rect (its first primitives), then a label's or a text button's
/// glyphs laid out again from kept lines. Nothing else of it may be drawn.
struct Reloc {
    /// The size and direction it was drawn at.
    geometry: ([f32; 2], bool),
    /// The `style_box` records over its rect.
    behind: Vec<u8>,
    /// The primitives they make.
    boxes: u32,
    text: Option<(glyphs::Recipe, glyphs::Drawn)>,
}

/// What a node drawn again at its new size draws.
struct Relocated {
    geometry: ([f32; 2], bool),
    boxes: Vec<UiPrim>,
    /// The glyphs, when they moved.
    glyphs: Option<Vec<widgets::label::GlyphDraw>>,
}

/// Whether `bytes` holds only `style_box` records over the rect (0, 0, `size`).
fn whole_rect_boxes(bytes: &[u8], size: [f32; 2]) -> bool {
    let rect = [0.0, 0.0, size[0], size[1]].map(f32::to_bits);
    cmd::records(bytes)
        .iter()
        .all(|(op, w)| *op == cmd::STYLE_BOX && w.len() == 6 && w[2..] == rect)
}

/// `style_box` records `bytes` over the rect (0, 0, `size`).
fn resized_boxes(bytes: &[u8], size: [f32; 2]) -> Vec<u8> {
    let mut words: Vec<u32> = (bytes.as_chunks::<4>().0.iter())
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    let mut i = 0;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        words[i + 5] = size[0].to_bits();
        words[i + 6] = size[1].to_bits();
        i += n + 1;
    }
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Node `e` drawn from `r` at its current size; none when that takes painting it.
fn relocate(world: &World, e: Entity, r: &Reloc, textures: &atlas::Textures) -> Option<Relocated> {
    let geometry = glyphs::geometry(world, e);
    if geometry.1 != r.geometry.1 {
        return None;
    }
    let mut missing = false;
    let mut placed = |t: Entity| {
        let got = textures.get(t);
        missing |= got.is_none();
        got
    };
    let boxes = paint::paint(&resized_boxes(&r.behind, geometry.0), world, &mut placed);
    if missing || boxes.prims.len() != r.boxes as usize || !boxes.customs.is_empty() {
        return None;
    }
    let glyphs = match &r.text {
        None => None,
        Some((recipe, drawn)) => {
            let draws = recipe.draws(geometry.0)?;
            (draws != drawn.draws).then_some(draws)
        }
    };
    Some(Relocated {
        geometry,
        boxes: boxes.prims,
        glyphs,
    })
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
        let wgsl = world.register_blob(WGSL_BLOB);
        Draw {
            draw,
            pixels,
            wgsl,
            lists: UI_LIST_BLOBS.map(|name| world.register_blob(name)),
            changes: world.register_blob(UI_CHANGES_BLOB),
            texels: world.register_blob(luna_renderer::PIXELS_BLOB),
            written: world.register_blob(UI_WRITTEN_BLOB),
            draw_log: world.track_blob_changes(draw),
            style_log: {
                let id = world.register_blob(crate::style::RESOLVED_BLOB);
                world.track_blob_changes(id)
            },
            pixels_log: world.track_blob_changes(pixels),
            texture_log: changed::<UiTexture>(world),
            target_log: changed::<GpuTexture>(world),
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
                changed::<UiModulate>(world),
                changed::<UiMaterial>(world),
                changed::<UiSettings>(world),
                world.track_blob_changes(wgsl),
            ],
            runs: Default::default(),
            pools: Default::default(),
            published: BTreeSet::new(),
            textures: atlas::Textures::default(),
            images: Images::default(),
            users: Default::default(),
            drawn: 0,
            primitives: 0,
            batches: 0,
            ready: false,
            glyphs: glyphs::Glyphs::new(),
            relocs: Default::default(),
            root_log: changed::<UiRoot>(world),
            scales: HashMap::new(),
            walked: vec![],
            snapped: true,
            reshaped: false,
            label_logs: {
                let text = world.register_blob(text::TEXT_BLOB);
                let stops = world.register_blob(text::TAB_STOPS_BLOB);
                vec![
                    changed::<text::UiLabel>(world),
                    changed::<widgets::text_edit::draw::UiTextEditPaint>(world),
                    changed::<widgets::rich_text::UiRichText>(world),
                    changed::<widgets::rich_text::UiRichTextState>(world),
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
                changed::<widgets::joystick::UiJoystick>(world),
                changed::<widgets::joystick::UiJoystickState>(world),
                changed::<widgets::range::UiRange>(world),
                changed::<widgets::range::UiSlider>(world),
                changed::<widgets::range::UiScrollBar>(world),
                changed::<widgets::range::UiProgress>(world),
                changed::<widgets::range::UiTextureProgress>(world),
                // Hover and focus light sliders and scroll bars.
                changed::<widgets::button::UiPressable>(world),
                changed::<widgets::button::UiButton>(world),
                changed::<widgets::button::UiCheck>(world),
                changed::<widgets::button::UiLink>(world),
                changed::<widgets::button::UiTextureButton>(world),
                changed::<widgets::foldable::UiFoldable>(world),
                changed::<widgets::line_edit::UiTextEdit>(world),
                changed::<widgets::line_edit::UiLineEdit>(world),
                changed::<widgets::spin_box::UiSpinBox>(world),
                changed::<widgets::menu::UiMenuItem>(world),
                changed::<widgets::menu::UiMenuRow>(world),
                changed::<widgets::menu_button::UiOptionButton>(world),
                changed::<widgets::item_list::UiItemList>(world),
                changed::<widgets::item_list::UiListItem>(world),
                changed::<widgets::subviewport::UiSubViewportHost>(world),
                changed::<widgets::video::UiVideo>(world),
                changed::<widgets::graph::UiGraphEdit>(world),
                changed::<widgets::graph::UiGraphElement>(world),
                changed::<widgets::graph_node::UiGraphNode>(world),
                changed::<widgets::graph_frame::UiGraphFrame>(world),
                {
                    let id = world.register_blob(widgets::graph_node::SLOTS_BLOB);
                    world.track_blob_changes(id)
                },
                changed::<UiState>(world),
            ],
            text_logs: {
                let mut logs = vec![
                    changed::<text::UiLabelSettings>(world),
                    changed::<text::UiFont>(world),
                    changed::<text::UiTranslation>(world),
                    changed::<UiSettings>(world),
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
        if luna_renderer::renderer_handle(world).is_none() {
            self.ready = false;
            return;
        }
        let mut missed = false;
        let mut read = |world: &World, c: &mut ChangeCursor| match world.read_changes(c) {
            Some(v) => v.to_vec(),
            None => {
                missed = true;
                vec![]
            }
        };
        // Gathered hashed, then sorted once for painting.
        let mut drawn: luna_ecs::EntitySet = read(world, &mut self.draw_log).into_iter().collect();
        drawn.extend(read(world, &mut self.style_log));
        let mut textures: BTreeSet<Entity> =
            read(world, &mut self.pixels_log).into_iter().collect();
        textures.extend(read(world, &mut self.texture_log));
        textures.extend(read(world, &mut self.target_log));
        let mut boxes = vec![];
        for c in &mut self.box_logs {
            boxes.extend(read(world, c));
        }
        let mut walk = false;
        for c in &mut self.walk_logs {
            walk |= !read(world, c).is_empty();
        }
        let mut labels = luna_ecs::EntitySet::default();
        for c in &mut self.label_logs {
            labels.extend(read(world, c));
        }
        let (mut sized, mut moved): (Vec<Entity>, luna_ecs::EntitySet) = Default::default();
        for (i, c) in self.geometry_logs.iter_mut().enumerate() {
            match i < RECT_LOGS {
                true => sized.extend(read(world, c)),
                false => moved.extend(read(world, c)),
            }
        }
        sized.sort_unstable();
        sized.dedup();
        let geometry = sized.clone();
        let mut all_labels = false;
        for c in &mut self.text_logs {
            all_labels |= !read(world, c).is_empty();
        }
        let roots = read(world, &mut self.root_log);
        let rooted = !roots.is_empty();
        for e in roots {
            let scale = world.get::<UiRoot>(e).map(|r| r.scale);
            let was = match scale {
                Some(s) => self.scales.insert(e, s),
                None => self.scales.remove(&e),
            };
            all_labels |= was != scale;
        }
        let full = !self.ready || missed;
        self.reshaped = false;
        let mut relocate = vec![];
        // A full repaint paints every node anyway.
        if !full {
            // Worked out in parallel: what each resized node needs.
            let (relocs, kept) = (&self.relocs, &moved);
            let needs = layout::par_map(world, &sized, |e| {
                let only_rect = !all_labels && !kept.contains(&e) && !labels.contains(&e);
                (relocs.get(&e).filter(|_| only_rect))
                    .map(|r| r.geometry != glyphs::geometry(world, e))
            });
            for (e, need) in sized.into_iter().zip(needs) {
                match need {
                    Some(true) => relocate.push(e),
                    Some(false) => {}
                    None => {
                        moved.insert(e);
                    }
                }
            }
            // shortcut: a panel paints again when it only moves too; compare its painted size
            // when panels are many.
            let panel = |e: Entity| {
                world.get::<UiPanelBox>(e).is_some()
                    || widgets::visuals::draws(world, e)
                    || widgets::joystick::draws(world, e)
                    || widgets::range::draws(world, e)
                    || widgets::button::draws(world, e)
                    || widgets::foldable::draws(world, e)
                    || widgets::line_edit::draws(world, e)
                    || widgets::spin_box::draws(world, e)
                    || widgets::menu::draws(world, e)
                    || widgets::scroll::draws(world, e)
                    || widgets::item_list::draws(world, e)
                    || widgets::subviewport::draws(world, e)
                    || widgets::video::draws(world, e)
                    || widgets::text_edit::draw::draws(world, e)
                    || widgets::rich_text::draws(world, e)
                    || widgets::graph::draws(world, e)
            };
            let label = |e: Entity| {
                world.get::<text::UiLabel>(e).is_some() || widgets::rich_text::draws(world, e)
            };
            let moved: Vec<Entity> = moved.into_iter().collect();
            let glyphs = &self.glyphs;
            let needs = layout::par_map(world, &moved, |e| {
                (
                    panel(e),
                    // A graph node draws its ports where its children are.
                    widgets::graph_node::slot_owner(world, e),
                    label(e) && glyphs.reshaped(world, e),
                )
            });
            for (e, (panel, owner, label)) in moved.into_iter().zip(needs) {
                if panel {
                    drawn.insert(e);
                }
                drawn.extend(owner);
                if label {
                    labels.insert(e);
                }
            }
        }
        if full || all_labels {
            labels = text_nodes(world).into_iter().collect();
        }
        // Former labels too: painting a node that is gone frees its primitives.
        drawn.extend(labels.into_iter().filter(|&e| {
            world.get::<text::UiLabel>(e).is_some()
                || widgets::rich_text::draws(world, e)
                || self.glyphs.was_painted(e)
        }));
        self.glyphs.next_frame();
        if full {
            self.reset(world);
            let mut nodes = vec![];
            world
                .query::<(Entity, &UiNode)>()
                .for_each(world, |(e, _)| nodes.push(e));
            drawn.extend(nodes.into_iter().filter(|&e| {
                world.blob(e, self.draw).is_some()
                    || world.get::<UiPanelBox>(e).is_some()
                    || widgets::visuals::draws(world, e)
                    || widgets::joystick::draws(world, e)
                    || widgets::range::draws(world, e)
                    || widgets::button::draws(world, e)
                    || widgets::foldable::draws(world, e)
                    || widgets::line_edit::draws(world, e)
                    || widgets::spin_box::draws(world, e)
                    || widgets::menu::draws(world, e)
                    || widgets::scroll::draws(world, e)
                    || widgets::item_list::draws(world, e)
                    || widgets::subviewport::draws(world, e)
                    || widgets::video::draws(world, e)
                    || widgets::text_edit::draw::draws(world, e)
                    || widgets::rich_text::draws(world, e)
                    || widgets::graph::draws(world, e)
            }));
            textures.clear();
        }
        for t in textures {
            if self.textures.get(t).is_none() {
                continue;
            }
            let moved = match target_size(world, t) {
                Some(size) => self.textures.place_target(t, Some(size), &mut self.images),
                None if self.images.targets.values().any(|v| v.0 == t) => {
                    self.textures.place_target(t, None, &mut self.images)
                }
                None => {
                    let image = image(world, t, self.pixels);
                    self.textures.place(t, image, &mut self.images)
                }
            };
            if moved.is_some() {
                drawn.extend(self.users.get(&t).into_iter().flatten().copied());
            }
        }
        for b in boxes {
            drawn.extend(self.users.get(&b).into_iter().flatten().copied());
        }
        let mut drawn: BTreeSet<Entity> = drawn.into_iter().collect();
        relocate.retain(|e| !drawn.contains(e));
        self.relocate(world, relocate, &mut drawn);
        let moving = rooted || !geometry.is_empty();
        let mut before = patch::before(self, &drawn, full || walk || moving);
        self.paint_all(world, &drawn);
        if self.glyphs.upload(&mut self.images) {
            // A glyph page was cleared: labels drawn from it before draw again.
            before = None;
            let labels: BTreeSet<Entity> = text_nodes(world).into_iter().collect();
            self.paint_all(world, &labels);
            self.glyphs.upload(&mut self.images);
            drawn.extend(labels);
        }
        let patched = patch::apply(self, world, before);
        let mut entries: Vec<Entity> = drawn.iter().copied().collect();
        entries.extend(geometry);
        let moved = !patched
            && !full
            && !walk
            && !self.reshaped
            && (moving || !drawn.is_empty())
            && self.moves(world, &entries);
        if moved {
            let roots: Vec<(Entity, i32)> = self.walked.iter().map(|r| (r.0, r.1)).collect();
            self.publish(world, &roots, false);
        } else if !patched && (full || walk || moving || !drawn.is_empty()) {
            let (mut roots, misplaced) = self.walk(world);
            if !misplaced.is_empty() {
                // Nodes moved to another root: their primitives move to its pool.
                for &e in &misplaced {
                    self.paint(world, e);
                }
                drawn.extend(misplaced);
                roots = self.walk(world).0;
            }
            self.publish(world, &roots, full);
        }
        self.publish_images(world);
        let (pages, loose) = self.textures.counts();
        DRAW_STATS.put(
            world,
            UiDrawStats {
                painted_nodes: drawn.len() as u32,
                drawn_nodes: self.drawn,
                primitives: self.primitives,
                batches: self.batches,
                atlas_pages: pages as u32,
                loose_textures: loose as u32,
            },
        );
        self.ready = true;
    }

    fn reset(&mut self, world: &mut World) {
        self.runs.clear();
        self.pools.clear();
        self.textures = atlas::Textures::default();
        self.glyphs = glyphs::Glyphs::new();
        self.relocs.clear();
        self.users.clear();
        for e in std::mem::take(&mut self.images).entities.into_values() {
            world.despawn(e);
        }
    }

    fn free(&mut self, e: Entity) {
        self.relocs.remove(&e);
        if let Some(run) = self.runs.remove(&e) {
            self.reshaped = true;
            if let Some(pool) = self.pools.get_mut(&run.root) {
                pool.free_prims.0.push((run.prims, run.prim_cap));
                pool.free_xforms.0.push((run.xforms, run.xform_cap));
                pool.runs -= 1;
            }
            for t in run.textures {
                if let Some(u) = self.users.get_mut(&t) {
                    u.remove(&e);
                }
            }
        }
    }

    /// Draws `nodes` again at their new size from what they keep, working that out in
    /// parallel; the nodes this cannot draw go to `drawn` to be painted.
    fn relocate(&mut self, world: &World, nodes: Vec<Entity>, drawn: &mut BTreeSet<Entity>) {
        let (relocs, textures) = (&self.relocs, &self.textures);
        let moved = layout::par_map(world, &nodes, |e| relocate(world, e, &relocs[&e], textures));
        for (e, m) in nodes.into_iter().zip(moved) {
            let (Some(m), Some(run)) = (m, self.runs.get(&e)) else {
                drawn.insert(e);
                continue;
            };
            let r = self.relocs.get_mut(&e).unwrap();
            let Some(pool) = self.pools.get_mut(&run.root) else {
                drawn.insert(e);
                continue;
            };
            let mut prims = m.boxes;
            if let (Some(draws), Some((_, d))) = (m.glyphs, &mut r.text) {
                d.draws = draws;
                let ids = &mut self.textures;
                let (text, bitmaps) =
                    self.glyphs
                        .prims(world, d, &mut || ids.id(), &mut self.images);
                if !bitmaps.is_empty() || r.boxes as usize + text.len() != run.count as usize {
                    drawn.insert(e);
                    continue;
                }
                prims.extend(text);
            }
            for (i, mut p) in prims.iter().copied().enumerate() {
                p.xform += run.xforms;
                let old = &mut pool.prims[run.prims as usize + i];
                self.reshaped |= !batched_alike(old, &p);
                *old = p;
            }
            pool.change(ui_buffer::PRIMS, run.prims..run.prims + prims.len() as u32);
            r.geometry = m.geometry;
            self.glyphs.moved(e, m.geometry);
        }
    }

    /// Rebuilds `e`'s primitives from its `draw` blob into its root's pool.
    fn paint(&mut self, world: &World, e: Entity) {
        let drawing = drawing(world, e, self.draw);
        self.place(world, e, drawing, None);
    }

    fn place_texture(&mut self, world: &World, t: Entity) {
        place_texture(world, t, self.pixels, &mut self.textures, &mut self.images);
    }

    /// Paints `nodes`, working out their drawings in parallel when there are many.
    fn paint_all(&mut self, world: &World, nodes: &BTreeSet<Entity>) {
        let nodes: Vec<Entity> = nodes.iter().copied().collect();
        let draw = self.draw;
        let (glyphs, textures) = (&self.glyphs, &self.textures);
        let mut drawings = layout::par_map(world, &nodes, |e| {
            let d = drawing(world, e, draw);
            let ready = ready(world, &d, glyphs, textures);
            (d, ready)
        });
        // The glyphs and textures not placed yet are placed once for all the nodes that draw
        // them, then those nodes are built again.
        let keys = missing_glyphs(&drawings);
        let (mut missing, mut again) = (BTreeSet::new(), vec![]);
        for (k, (_, ready)) in drawings.iter_mut().enumerate() {
            if let Err(m) = ready {
                missing.extend(m.textures.drain(..));
                again.push(k);
            }
        }
        if !again.is_empty() {
            let ids = &mut self.textures;
            self.glyphs
                .place(world, &keys, &mut || ids.id(), &mut self.images);
            for t in missing {
                self.place_texture(world, t);
            }
            let (glyphs, textures, ds) = (&self.glyphs, &self.textures, &drawings);
            let built =
                layout::par_map(world, &again, |k| ready(world, &ds[k].0, glyphs, textures));
            for (k, r) in again.into_iter().zip(built) {
                drawings[k].1 = r;
            }
        }
        let cleared = self.glyphs.cleared();
        // Room made once: growing these maps would move their entries again and again.
        self.runs.reserve(nodes.len());
        self.relocs.reserve(nodes.len());
        for (e, (d, ready)) in nodes.into_iter().zip(drawings) {
            let ready = ready.ok();
            // A page cleared for a node painted here takes glyphs the others found.
            let ready = ready.filter(|_| self.glyphs.cleared() == cleared);
            self.place(world, e, d, ready);
        }
    }

    /// Turns `e`'s drawing into primitives in its root's pool, from its primitives when they
    /// are `ready`.
    fn place(&mut self, world: &World, e: Entity, d: Drawing, ready: Option<Ready>) {
        let Drawing {
            geometry,
            behind,
            text: shown,
            own,
            root,
        } = d;
        let (text, boxes, mut painted, own_drawing) = match ready {
            Some(r) => {
                self.glyphs.painted(world, e, shown.as_ref(), &r.pages);
                (r.text, r.boxes, r.own, r.own_drawing)
            }
            None => {
                let ids = &mut self.textures;
                let (text, bitmaps) =
                    self.glyphs
                        .paint(world, e, shown.as_ref(), &mut || ids.id(), &mut self.images);
                let pixels = self.pixels;
                let (textures, images) = (&mut self.textures, &mut self.images);
                let mut place = |t: Entity| {
                    place_texture(world, t, pixels, textures, images);
                    textures.get(t)
                };
                let boxes = paint::paint(&behind, world, &mut place);
                let own_drawing = !own.0.is_empty() || !bitmaps.is_empty() || !own.1.is_empty();
                let bytes = [own.0, bitmaps.to_bytes(), own.1].concat();
                let painted = paint::paint(&bytes, world, &mut place);
                (text, boxes, painted, own_drawing)
            }
        };
        let n_boxes = boxes.prims.len() as u32;
        // Boxes and visuals set no transforms, so their primitives keep the node's own entry.
        painted
            .prims
            .splice(0..0, boxes.prims.into_iter().chain(text));
        painted.textures.extend(boxes.textures);
        let text = match shown {
            None => Some(None),
            Some(glyphs::Text {
                drawn: Some(d),
                recipe: Some(r),
                ..
            }) => Some(Some((r, d))),
            Some(_) => None,
        };
        let kept = text.filter(|_| {
            !own_drawing && boxes.customs.is_empty() && whole_rect_boxes(&behind, geometry.0)
        });
        let reloc = kept.map(|text| Reloc {
            geometry,
            behind,
            boxes: n_boxes,
            text,
        });
        let old = self.runs.get(&e).filter(|r| r.root == root);
        let n = painted.prims.len() as u32;
        let x = painted.customs.len() as u32 + 1;
        let fits = old.is_some_and(|r| n <= r.prim_cap && x <= r.xform_cap);
        if n == 0 || !fits {
            self.free(e);
        }
        match reloc {
            Some(r) if n > 0 => self.relocs.insert(e, r),
            _ => self.relocs.remove(&e),
        };
        for t in &painted.textures {
            self.users.entry(*t).or_default().insert(e);
        }
        if n == 0 {
            return;
        }
        let pool = self.pools.entry(root).or_default();
        if !fits {
            let mut len = pool.prims.len() as u32;
            let prims = pool.free_prims.alloc(n, &mut len);
            pool.prims.resize(len as usize, Default::default());
            let mut len = pool.xforms.len() as u32;
            let xforms = pool.free_xforms.alloc(x, &mut len);
            pool.xforms.resize(len as usize, UiXform::default());
            pool.runs += 1;
            self.runs.insert(
                e,
                Run {
                    root,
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
        self.reshaped |= !fits || run.count != n || run.customs.len() != painted.customs.len();
        for (i, mut p) in painted.prims.into_iter().enumerate() {
            p.xform += run.xforms;
            let old = &mut pool.prims[run.prims as usize + i];
            self.reshaped |= !batched_alike(old, &p);
            *old = p;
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
        pool.change(ui_buffer::PRIMS, run.prims..run.prims + n);
    }

    /// Writes the draw lists that changed onto their `roots` (with their layers) and takes the
    /// lists off entities that are no longer drawn roots. `full`: everything changed.
    fn publish(&mut self, world: &mut World, roots: &[(Entity, i32)], full: bool) {
        for &(root, layer) in roots {
            let pool = self.pools.entry(root).or_default();
            if full {
                let lens = [
                    pool.prims.len(),
                    pool.order.len(),
                    pool.xforms.len(),
                    pool.clips.len(),
                    pool.batches.len(),
                ];
                pool.changes.clear();
                for (k, len) in (0..).zip(lens) {
                    pool.change(k, 0..len as u32);
                }
            }
            // A blob of the same length takes only the changed ranges, in place.
            let sizes = [
                size_of::<UiPrim>(),
                size_of::<u32>(),
                size_of::<UiXform>(),
                size_of::<UiClip>(),
                size_of::<UiBatch>(),
            ];
            let bytes: [&[u8]; 5] = [
                cast(&pool.prims),
                cast(&pool.order),
                cast(&pool.xforms),
                cast(&pool.clips),
                cast(&pool.batches),
            ];
            let list = world.get::<UiDrawList>(root).copied();
            let r = world.get::<UiRoot>(root).copied().unwrap_or_default();
            let header = target::list(&r, layer);
            if pool.changes.is_empty()
                && list.is_some_and(|l| UiDrawList { version: 0, ..l } == header)
            {
                continue;
            }
            for (k, &id) in self.lists.iter().enumerate() {
                let mut changed = pool.changes.iter().filter(|r| r.buffer == k as u32);
                let same = world.blob(root, id).map(<[u8]>::len) == Some(bytes[k].len());
                if same {
                    for r in changed {
                        let s = sizes[k];
                        let at = (r.start as usize * s).min(bytes[k].len());
                        let end = (r.end as usize * s).min(bytes[k].len());
                        world.write_blob_at(root, id, at, &bytes[k][at..end]);
                    }
                } else if changed.next().is_some() {
                    world.set_blob(root, id, bytes[k]);
                }
            }
            let version = match list {
                Some(l) if pool.changes.is_empty() => l.version,
                Some(l) => l.version.wrapping_add(1),
                None => 1,
            };
            world.set_blob(root, self.changes, cast(&pool.changes));
            world.insert(root, (UiDrawList { version, ..header },));
            pool.changes.clear();
        }
        let now: BTreeSet<Entity> = roots.iter().map(|r| r.0).collect();
        for &e in self.published.difference(&now) {
            unpublish_root(world, e);
        }
        // Only drawn roots publish; pools of other trees start over when they are drawn.
        self.pools.retain(|e, p| {
            p.changes.clear();
            p.runs > 0 || now.contains(e)
        });
        self.published = now;
    }

    /// Writes the textures written since the last publish onto their entities and despawns
    /// those of textures that are gone.
    fn publish_images(&mut self, world: &mut World) {
        let images = &mut self.images;
        images.entities.retain(|id, &mut e| {
            let kept = images.textures.contains_key(id) || images.targets.contains_key(id);
            if !kept {
                world.despawn(e);
            }
            kept
        });
        for (&id, &(texture, [width, height])) in &images.targets {
            let e = *images
                .entities
                .entry(id)
                .or_insert_with(|| world.spawn_empty());
            let t = UiDrawTexture {
                id,
                width,
                height,
                version: 1,
            };
            let source = UiDrawTarget {
                texture: Some(texture),
            };
            if world.get::<UiDrawTexture>(e) != Some(&t) {
                world.insert(e, (t,));
            }
            if world.get::<UiDrawTarget>(e) != Some(&source) {
                world.insert(e, (source,));
            }
        }
        let mut written: BTreeMap<u32, Vec<[u32; 4]>> = BTreeMap::new();
        for (id, rect) in images.written.drain(..) {
            written.entry(id).or_default().push(rect);
        }
        for (id, rects) in written {
            let Some(image) = images.textures.get(&id) else {
                continue;
            };
            let e = *images
                .entities
                .entry(id)
                .or_insert_with(|| world.spawn_empty());
            let version = world
                .get::<UiDrawTexture>(e)
                .map_or(1, |t| t.version.wrapping_add(1));
            // shortcut: the whole page is copied into the World on every write; write ranges
            // in place once blobs can be edited in place.
            world.set_blob(e, self.texels, image.rgba.clone());
            world.set_blob(e, self.written, cast(&rects));
            let t = UiDrawTexture {
                id,
                width: image.width,
                height: image.height,
                version,
            };
            world.insert(e, (t,));
        }
    }

    /// Rebuilds the order list, transform and clip entries and batches of every screen and
    /// window root, marking what differs from before. Returns the roots with their layers, and
    /// the nodes found under a root other than the one whose pool holds their primitives.
    fn walk(&mut self, world: &mut World) -> (Vec<(Entity, i32)>, Vec<Entity>) {
        let snap = all::<UiSettings>(world)
            .first()
            .is_none_or(|(_, s)| s.snap_controls_to_pixels);
        let mut roots: Vec<(i32, u64, Entity, f32)> = all::<UiRoot>(world)
            .into_iter()
            .filter(|(e, r)| {
                target::drawn(r)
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
        self.walked = roots.iter().map(|r| (r.2, r.0, r.3)).collect();
        self.snapped = snap;
        let world: &World = world;
        let mut misplaced = vec![];
        (self.drawn, self.primitives, self.batches) = (0, 0, 0);
        for &(_, _, root, scale) in &roots {
            let mut w = Walk {
                world,
                runs: &self.runs,
                root,
                pool: self.pools.entry(root).or_default(),
                wgsl: self.wgsl,
                clips: vec![UiClip::default()],
                aabbs: vec![None],
                dirty: vec![],
                items: vec![],
                groups: vec![],
                layers: 0,
                misplaced: &mut misplaced,
                seen: vec![],
                snap,
                scale,
                origin: overlay::draw_origin(world, root),
            };
            let inherit = Inherit {
                nearest: false,
                repeat: 0,
                clip: 0,
            };
            w.visit(root, inherit);
            // Stable: within a z bucket, tree order stays.
            w.items.sort_by_key(|i| i.z);
            let (mut order, mut batches) = (vec![], vec![]);
            batch(&w.items, w.runs, w.pool, scale, &mut order, &mut batches);
            self.drawn += w.items.len() as u32;
            self.primitives += order.len() as u32;
            self.batches += batches.len() as u32;
            let (clips, dirty, pool) = (w.clips, w.dirty, w.pool);
            (pool.seen, pool.aabbs, pool.origin, pool.at) = (w.seen, w.aabbs, w.origin, None);
            if pool.clips != clips {
                pool.change(ui_buffer::CLIPS, 0..clips.len() as u32);
                pool.clips = clips;
            }
            if pool.order != order {
                pool.change(ui_buffer::ORDER, 0..order.len() as u32);
                pool.order = order;
            }
            if pool.batches != batches {
                pool.change(ui_buffer::BATCHES, 0..batches.len() as u32);
                pool.batches = batches;
            }
            for r in ranges(dirty) {
                pool.change(ui_buffer::XFORMS, r);
            }
        }
        let roots = roots.into_iter().map(|(layer, _, e, _)| (e, layer));
        (roots.collect(), misplaced)
    }
}

/// A drawing's primitives worked out without placing anything: its glyphs' and boxes' (and
/// whether it has a drawing of its own beyond them).
struct Ready {
    text: Vec<UiPrim>,
    pages: Vec<glyphs::Page>,
    boxes: paint::Painted,
    own: paint::Painted,
    own_drawing: bool,
}

/// Places texture `t` in the atlas (or as a target) unless it is placed.
fn place_texture(
    world: &World,
    t: Entity,
    pixels: BlobId,
    textures: &mut atlas::Textures,
    images: &mut Images,
) {
    if textures.get(t).is_none() {
        match target_size(world, t) {
            Some(size) => textures.place_target(t, Some(size), images),
            None => textures.place(t, image(world, t, pixels), images),
        };
    }
}

/// The glyphs `drawings` miss, each once, in the order the nodes first miss them (so the atlas
/// packs the same way every time); gathered in parallel.
fn missing_glyphs(drawings: &[(Drawing, Result<Ready, Missing>)]) -> Vec<luna_text::GlyphKey> {
    type Firsts = HashMap<luna_text::GlyphKey, (usize, usize)>;
    // Where each glyph is first missed: its node and its place among that node's glyphs.
    let add = |mut m: Firsts, (k, (_, r)): (usize, &(Drawing, Result<Ready, Missing>))| {
        if let Err(miss) = r {
            for (j, &g) in miss.glyphs.iter().enumerate() {
                m.entry(g).or_insert((k, j));
            }
        }
        m
    };
    let firsts = match drawings.len() {
        #[cfg(not(target_arch = "wasm32"))]
        64.. => {
            use rayon::prelude::*;
            let merge = |mut a: Firsts, b: Firsts| {
                for (g, at) in b {
                    let first = a.entry(g).or_insert(at);
                    *first = (*first).min(at);
                }
                a
            };
            let each = drawings.par_iter().enumerate();
            each.fold(Firsts::new, add).reduce(Firsts::new, merge)
        }
        _ => drawings.iter().enumerate().fold(Firsts::new(), add),
    };
    let mut keys: Vec<_> = firsts.into_iter().collect();
    keys.sort_unstable_by_key(|&(_, at)| at);
    keys.into_iter().map(|(g, _)| g).collect()
}

/// What a drawing reads that is not placed yet: glyphs and textures.
#[derive(Default)]
struct Missing {
    glyphs: Vec<luna_text::GlyphKey>,
    textures: Vec<Entity>,
}

/// The primitives of drawing `d` when every glyph and texture it reads is placed already;
/// otherwise what is not.
fn ready(
    world: &World,
    d: &Drawing,
    glyphs: &glyphs::Glyphs,
    textures: &atlas::Textures,
) -> Result<Ready, Missing> {
    let mut missing = Missing::default();
    let (text, bitmaps, pages) = match glyphs.ready(world, d.text.as_ref()) {
        Ok(r) => r,
        Err(keys) => {
            missing.glyphs = keys;
            (vec![], DrawList::new(), vec![])
        }
    };
    let mut placed = |t: Entity| {
        let got = textures.get(t);
        if got.is_none() {
            missing.textures.push(t);
        }
        got
    };
    let boxes = paint::paint(&d.behind, world, &mut placed);
    let own = &d.own;
    let own_drawing = !own.0.is_empty() || !bitmaps.is_empty() || !own.1.is_empty();
    let painted = if own_drawing {
        let bytes = [&own.0[..], &bitmaps.to_bytes(), &own.1].concat();
        paint::paint(&bytes, world, &mut placed)
    } else {
        paint::Painted::default()
    };
    if !missing.glyphs.is_empty() || !missing.textures.is_empty() {
        return Err(missing);
    }
    Ok(Ready {
        text,
        pages,
        boxes,
        own: painted,
        own_drawing,
    })
}

/// What node `e` draws, worked out from the World alone: its boxes and visuals, its text's
/// glyphs, and its own drawing (`own.0` before its bitmap glyphs, its `draw` blob after).
struct Drawing {
    /// The size and direction it is drawn at.
    geometry: ([f32; 2], bool),
    behind: Vec<u8>,
    text: Option<glyphs::Text>,
    own: (Vec<u8>, Vec<u8>),
    /// The top of its tree.
    root: Entity,
}

fn drawing(world: &World, e: Entity, draw: BlobId) -> Drawing {
    let blob = world
        .get::<UiNode>(e)
        .and_then(|_| world.blob(e, draw))
        .unwrap_or(&[]);
    // A panel's or label's box and a static visual draw first, then the label's text, then the
    // node's own drawing.
    let behind = [
        layout::arrangers::panel::drawing(world, e),
        widgets::visuals::drawing(world, e),
        widgets::joystick::drawing(world, e),
        widgets::label::drawing(world, e),
        widgets::range::drawing(world, e),
        widgets::button::drawing(world, e),
        widgets::line_edit::drawing(world, e),
        widgets::spin_box::drawing(world, e),
        widgets::menu::drawing(world, e),
        widgets::scroll::drawing(world, e),
        widgets::item_list::drawing(world, e),
        widgets::subviewport::drawing(world, e),
        widgets::video::drawing(world, e),
        widgets::text_edit::draw::drawing(world, e),
        widgets::code_edit_assist::drawing(world, e),
        widgets::rich_text::drawing(world, e),
        widgets::graph::drawing(world, e),
    ]
    .concat();
    let text = glyphs::text(world, e);
    // A foldable container's boxes may be drawn upside down, so they take transforms; a rich
    // text label's underlines and `[fgcolor]` boxes go over its glyphs.
    let own = [
        widgets::foldable::drawing(world, e),
        widgets::rich_text::front(world, e),
        widgets::text_edit::draw::over(world, e),
    ]
    .concat();
    Drawing {
        geometry: glyphs::geometry(world, e),
        behind,
        text,
        own: (own, blob.to_vec()),
        root: top(world, e),
    }
}

/// The top of `e`'s UI tree.
fn top(world: &World, mut e: Entity) -> Entity {
    while let Some(p) = tree::parent(world, e) {
        e = p;
    }
    e
}

fn cast<T: bytemuck::Pod>(items: &[T]) -> &[u8] {
    bytemuck::cast_slice(items)
}

/// Label nodes.
fn text_nodes(world: &mut World) -> Vec<Entity> {
    let mut out = vec![];
    world
        .query::<(Entity, &text::UiLabel, &UiNode)>()
        .for_each(world, |(e, _, _)| out.push(e));
    let rich = all::<widgets::rich_text::UiRichText>(world)
        .into_iter()
        .map(|(e, _)| e);
    out.extend(rich.filter(|&e| widgets::rich_text::draws(world, e)));
    out
}

/// The size of `t` when it is a render target UI primitives can sample (`RGBA8` or `RGBA16F`
/// with `RENDER_TARGET` usage).
fn target_size(world: &World, t: Entity) -> Option<[u32; 2]> {
    let g = world.get::<GpuTexture>(t)?;
    let format = matches!(g.format, GpuTexture::RGBA8 | GpuTexture::RGBA16F);
    (format && g.usage & GpuTexture::RENDER_TARGET != 0).then_some([g.width, g.height])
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
    runs: &'a luna_ecs::EntityMap<Run>,
    root: Entity,
    pool: &'a mut Pool,
    wgsl: BlobId,
    clips: Vec<UiClip>,
    /// Root-space bounds of the axis-aligned clip entries.
    aabbs: Vec<Option<[f32; 4]>>,
    /// Transform entries written with new values.
    dirty: Vec<u32>,
    /// Nodes in draw order within each z.
    items: Vec<Item>,
    /// The `clip_children` groups being visited, innermost last: their z and layer.
    groups: Vec<(i32, u32)>,
    /// Layers handed out.
    layers: u32,
    /// Drawn nodes whose primitives are in another root's pool.
    misplaced: &'a mut Vec<Entity>,
    /// The nodes visited, in order.
    seen: Vec<Seen>,
    snap: bool,
    scale: f32,
    /// Where the root's draw list starts in the screen's space.
    origin: [f32; 2],
}

/// Godot's canvas item z range.
const Z_RANGE: i32 = 4096;
/// Nodes whose accumulated alpha is below this are not drawn, nor their children (Godot).
const MIN_ALPHA: f32 = 0.007;

impl Walk<'_> {
    fn visit(&mut self, e: Entity, inherit: Inherit) {
        let k = self.seen.len();
        self.seen.push(Seen {
            e,
            z: 0,
            flags: 0,
            clip: inherit.clip,
            parent_clip: inherit.clip,
            own_clip: NO_CLIP,
            hidden: false,
            culled: true,
            end: 0,
        });
        self.visit_node(e, inherit, k);
        self.seen[k].end = self.seen.len() as u32;
    }

    fn visit_node(&mut self, e: Entity, inherit: Inherit, k: usize) {
        let world = self.world;
        let canvas = world.get::<UiCanvas>(e).copied().unwrap_or_default();
        let mut g = world.get::<UiGlobal>(e).copied().unwrap_or_default();
        g.xform[4] -= self.origin[0];
        g.xform[5] -= self.origin[1];
        if !canvas.visible || g.modulate[3] < MIN_ALPHA {
            self.seen[k].hidden = true;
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
                Some(c) => {
                    here.clip = c;
                    self.seen[k].own_clip = c;
                }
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
        let custom = canvas
            .material
            .filter(|&m| world.blob(m, self.wgsl).is_some())
            .map_or(0, Entity::to_bits);
        let run = self.runs.get(&e).filter(|r| r.count > 0);
        if run.is_some_and(|r| r.root != self.root) {
            self.misplaced.push(e);
        }
        let drawn = run.is_some_and(|r| r.root == self.root);
        let z = g.z.clamp(-Z_RANGE, Z_RANGE);
        let flags = u32::from(here.nearest)
            | here.repeat << xform_flags::REPEAT_SHIFT
            | (blend as u32) << xform_flags::BLEND_SHIFT;
        let seen = &mut self.seen[k];
        (seen.z, seen.flags, seen.clip, seen.culled) = (z, flags, here.clip, false);
        if drawn {
            let at = Placing {
                snap: self.snap,
                scale: self.scale,
            };
            at.entries(
                world,
                self.pool,
                &self.runs[&e],
                e,
                &g,
                flags,
                here.clip,
                &mut self.dirty,
            );
        }
        let behind = |c: &Entity| {
            world
                .get::<UiCanvas>(*c)
                .is_some_and(|c| c.show_behind_parent)
        };
        let children = tree::children(world, e);
        let item = |layer, shows| Item {
            z,
            node: e,
            blend,
            material: custom,
            layer,
            shows,
        };
        // The innermost group of this z holds the node (Godot's canvas groups are per z list).
        let layer = self
            .groups
            .iter()
            .rev()
            .find(|g| g.0 == z)
            .map_or(0, |g| g.1);
        if drawn && canvas.clip_children != CLIP_CHILDREN_DISABLED {
            // Children (all of them, in tree order) draw into a layer of their own, then the
            // node shows it through its alpha; with `AND_DRAW` the node is drawn there first.
            self.layers += 1;
            let k = self.layers;
            if canvas.clip_children == CLIP_CHILDREN_AND_DRAW {
                self.items.push(item(k, 0));
            }
            self.groups.push((z, k));
            for &c in &children {
                self.visit(c, here);
            }
            self.groups.pop();
            self.items.push(Item {
                blend: UiBlend::Mix,
                material: 0,
                ..item(layer, k)
            });
            return;
        }
        for &c in children.iter().filter(|c| behind(c)) {
            self.visit(c, here);
        }
        if drawn {
            self.items.push(item(layer, 0));
        }
        for &c in children.iter().filter(|c| !behind(c)) {
            self.visit(c, here);
        }
    }

    /// A clip entry for the rect (0, 0, `size`) under transform `x`, inside `parent`; `None`
    /// when less than half a pixel of it is left (nothing in it is drawn). Nested axis-aligned
    /// clips merge into one entry.
    fn clip(&mut self, x: [f32; 6], size: [f32; 2], parent: u32) -> Option<u32> {
        let (entry, aabb) = clip_entry(x, size, parent, self.scale, &self.clips, &self.aabbs)?;
        self.aabbs.push(aabb);
        self.clips.push(entry);
        Some(self.clips.len() as u32 - 1)
    }
}

/// The clip entry for the rect (0, 0, `size`) under transform `x` inside clip `parent` at
/// `scale`, and its root-space bounds when it is axis-aligned; `None` when less than half a
/// pixel of it is left. Nested axis-aligned clips merge into one entry.
fn clip_entry(
    x: [f32; 6],
    size: [f32; 2],
    parent: u32,
    scale: f32,
    clips: &[UiClip],
    aabbs: &[Option<[f32; 4]>],
) -> Option<(UiClip, Option<[f32; 4]>)> {
    if x[1] == 0.0 && x[2] == 0.0 && x[0] > 0.0 && x[3] > 0.0 {
        let mut r = [x[4], x[5], x[4] + size[0] * x[0], x[5] + size[1] * x[3]];
        let mut up = parent;
        if let Some(p) = aabbs[parent as usize] {
            r = [
                r[0].max(p[0]),
                r[1].max(p[1]),
                r[2].min(p[2]),
                r[3].min(p[3]),
            ];
            up = clips[parent as usize].parent;
        }
        if (r[2] - r[0]) * scale < 0.5 || (r[3] - r[1]) * scale < 0.5 {
            return None;
        }
        let entry = UiClip {
            axes: [1.0, 0.0, 0.0, 1.0],
            origin: [-r[0], -r[1]],
            size: [r[2] - r[0], r[3] - r[1]],
            parent: up,
            px_per_unit: scale,
            ..UiClip::default()
        };
        Some((entry, Some(r)))
    } else {
        let det = x[0] * x[3] - x[1] * x[2];
        let ppu = scale * det.abs().sqrt();
        if det == 0.0 || size[0] * ppu < 0.5 || size[1] * ppu < 0.5 {
            return None;
        }
        let axes = [x[3] / det, -x[1] / det, -x[2] / det, x[0] / det];
        let entry = UiClip {
            axes,
            origin: [
                -(axes[0] * x[4] + axes[2] * x[5]),
                -(axes[1] * x[4] + axes[3] * x[5]),
            ],
            size,
            parent,
            px_per_unit: ppu,
            ..UiClip::default()
        };
        Some((entry, None))
    }
}

/// How a root's transform entries are written: snapped to its pixels or not, at its scale.
#[derive(Clone, Copy)]
struct Placing {
    snap: bool,
    scale: f32,
}

impl Placing {
    /// Writes node `e`'s transform entries for its global `g` (in the root's list space); the
    /// entries that changed go to `dirty`.
    #[allow(clippy::too_many_arguments)]
    fn entries(
        &self,
        world: &World,
        pool: &mut Pool,
        run: &Run,
        e: Entity,
        g: &UiGlobal,
        flags: u32,
        clip: u32,
        dirty: &mut Vec<u32>,
    ) {
        let values = self.values(world, run, e, g, flags, clip);
        write_entries(pool, run.xforms, values, dirty);
    }

    /// Node `e`'s transform entries for its global `g`: its own, then one per custom
    /// transform.
    #[allow(clippy::too_many_arguments)]
    fn values(
        &self,
        world: &World,
        run: &Run,
        e: Entity,
        g: &UiGlobal,
        flags: u32,
        clip: u32,
    ) -> Vec<UiXform> {
        let mut x = g.xform;
        if self.snap && x[1] == 0.0 && x[2] == 0.0 {
            x[4] = (x[4] * self.scale).round() / self.scale;
            x[5] = (x[5] * self.scale).round() / self.scale;
        }
        let own = world
            .get::<UiModulate>(e)
            .map_or([1.0; 4], |m| m.self_color);
        let entry = |m: [f32; 6]| UiXform {
            axes: [m[0], m[1], m[2], m[3]],
            origin: [m[4], m[5]],
            flags,
            clip,
            modulate: std::array::from_fn(|i| g.modulate[i] * own[i]),
        };
        let customs = run.customs.iter().map(|c| entry(layout::mul(&x, c)));
        std::iter::once(entry(x)).chain(customs).collect()
    }
}

/// Writes transform entries from `at` on; the ones that changed go to `dirty`.
fn write_entries(pool: &mut Pool, at: u32, values: Vec<UiXform>, dirty: &mut Vec<u32>) {
    for (k, entry) in values.into_iter().enumerate() {
        let at = at as usize + k;
        if pool.xforms[at] != entry {
            pool.xforms[at] = entry;
            dirty.push(at as u32);
        }
    }
}

/// What a moved node asks of [`Draw::moves`].
enum Move {
    /// Nothing: it was not drawn.
    Hidden,
    /// Its clip left nothing of it; check that it still does.
    Clipped,
    /// A walk: it changed its z, turned transparent or started or stopped clipping.
    Walk,
    /// Its new transform entries (from the given entry on) and whether it clips.
    Entries(Option<(u32, Vec<UiXform>)>, bool),
}

/// Whether the walk left `s` out because its clip left nothing of it.
fn clipped_away(s: &Seen) -> bool {
    s.culled && !s.hidden
}

/// Whether `a` and `b` batch the same way: the same texture and kind of glyph.
fn batched_alike(a: &UiPrim, b: &UiPrim) -> bool {
    let lcd = |p: &UiPrim| p.kind_flags & 0xff == PrimKind::GlyphLcd as u32;
    a.texture == b.texture && lcd(a) == lcd(b)
}

impl Draw {
    /// Moves the transform and clip entries of `nodes` (and of the clips inside a moved clip)
    /// to where their globals and rects now put them, as the last walk wrote them. False when
    /// a walk would order, batch or clip anything differently: a root added, removed or
    /// rescaled, a moved node that was culled, changes its z or turns transparent, or a clip
    /// that leaves nothing; the walk then rewrites the entries.
    fn moves(&mut self, world: &mut World, nodes: &[Entity]) -> bool {
        let snap = all::<UiSettings>(world)
            .first()
            .is_none_or(|(_, s)| s.snap_controls_to_pixels);
        let mut roots: Vec<(i32, u64, Entity, f32)> = all::<UiRoot>(world)
            .into_iter()
            .filter(|(e, r)| {
                target::drawn(r)
                    && world.get::<UiNode>(*e).is_some()
                    && tree::parent(world, *e).is_none()
            })
            .map(|(e, r)| {
                let scale = if r.scale > 0.0 { r.scale } else { 1.0 };
                (r.layer, e.to_bits(), e, scale)
            })
            .collect();
        roots.sort_by_key(|r| (r.0, r.1));
        let same = roots
            .iter()
            .map(|r| (r.2, r.0, r.3))
            .eq(self.walked.iter().copied());
        if snap != self.snapped || !same {
            return false;
        }
        let world: &World = world;
        for &(_, _, root, scale) in &roots {
            let Some(pool) = self.pools.get_mut(&root) else {
                return false;
            };
            let origin = overlay::draw_origin(world, root);
            if origin != pool.origin {
                return false;
            }
            let global = |e: Entity| {
                let mut g = world.get::<UiGlobal>(e).copied().unwrap_or_default();
                g.xform[4] -= origin[0];
                g.xform[5] -= origin[1];
                g
            };
            let seen = &pool.seen;
            let at = pool.at.get_or_insert_with(|| {
                let at = seen.iter().enumerate();
                at.map(|(k, s)| (s.e, k as u32)).collect()
            });
            // Nodes no walk visited sit under a culled node: they stay undrawn.
            let mut ks: Vec<u32> = nodes.iter().filter_map(|e| at.get(e).copied()).collect();
            ks.sort_unstable();
            ks.dedup();
            let placing = Placing { snap, scale };
            let (seen, runs) = (&pool.seen, &self.runs);
            let moved = layout::par_map(world, &ks, |k| {
                let s = seen[k as usize];
                if s.hidden {
                    return Move::Hidden;
                }
                if s.culled {
                    return Move::Clipped;
                }
                let g = global(s.e);
                if g.z.clamp(-Z_RANGE, Z_RANGE) != s.z || g.modulate[3] < MIN_ALPHA {
                    return Move::Walk;
                }
                // A label that starts or stops clipping its text.
                let clip_text = world.get::<text::UiLabel>(s.e).is_some_and(|l| l.clip_text);
                let clip_contents = world.get::<UiCanvas>(s.e).is_some_and(|c| c.clip_contents);
                if (clip_text || clip_contents) != (s.own_clip != NO_CLIP) {
                    return Move::Walk;
                }
                let run = runs.get(&s.e).filter(|r| r.count > 0 && r.root == root);
                let entries = run.map(|run| {
                    let values = placing.values(world, run, s.e, &g, s.flags, s.clip);
                    (run.xforms, values)
                });
                Move::Entries(entries, s.own_clip != NO_CLIP)
            });
            let mut clipping = vec![];
            for (&k, m) in ks.iter().zip(&moved) {
                match m {
                    Move::Walk => return false,
                    Move::Clipped => clipping.push(k),
                    Move::Entries(_, true) => {
                        let s = pool.seen[k as usize];
                        let clips = |j: &u32| {
                            let s = pool.seen[*j as usize];
                            s.own_clip != NO_CLIP || clipped_away(&s)
                        };
                        clipping.extend((k..s.end).filter(clips));
                    }
                    _ => {}
                }
            }
            let culled: HashSet<u32> = (clipping.iter().copied())
                .filter(|&k| clipped_away(&pool.seen[k as usize]))
                .collect();
            // Parents before children: a nested clip merges with the new bounds of its parent.
            clipping.sort_unstable();
            clipping.dedup();
            let (mut clips, mut aabbs) = (pool.clips.clone(), pool.aabbs.clone());
            for k in clipping {
                let s = pool.seen[k as usize];
                let size = world.get::<UiRect>(s.e).map_or([0.0; 2], |r| r.size);
                let made = clip_entry(
                    global(s.e).xform,
                    size,
                    s.parent_clip,
                    scale,
                    &clips,
                    &aabbs,
                );
                match made {
                    None if culled.contains(&k) => {}
                    Some((entry, aabb)) if !culled.contains(&k) => {
                        let c = s.own_clip as usize;
                        (clips[c], aabbs[c]) = (entry, aabb);
                    }
                    _ => return false,
                }
            }
            if clips != pool.clips {
                pool.change(ui_buffer::CLIPS, 0..clips.len() as u32);
                (pool.clips, pool.aabbs) = (clips, aabbs);
            }
            let mut dirty = vec![];
            for m in moved {
                if let Move::Entries(Some((at, values)), _) = m {
                    write_entries(pool, at, values, &mut dirty);
                }
            }
            for r in ranges(dirty) {
                pool.change(ui_buffer::XFORMS, r);
            }
        }
        true
    }
}

/// One node's drawing in a root's draw order.
#[derive(Clone, Copy)]
struct Item {
    z: i32,
    node: Entity,
    blend: UiBlend,
    /// Custom material entity bits, or 0.
    material: u64,
    /// The layer it draws into (0: the root's target).
    layer: u32,
    /// The layer its primitives show through their alpha (0: none).
    shows: u32,
}

/// Appends a root's order entries and batches: a batch breaks on a blend mode change, a custom
/// material change, an LCD text colour change, a texture that does not fit its texture group, and
/// a change of the layer drawn into or shown.
fn batch(
    items: &[Item],
    runs: &luna_ecs::EntityMap<Run>,
    pool: &Pool,
    scale: f32,
    order: &mut Vec<u32>,
    batches: &mut Vec<UiBatch>,
) {
    let start = batches.len();
    let mut shown = 0;
    for it in items {
        let run = &runs[&it.node];
        for i in run.prims..run.prims + run.count {
            let p = &pool.prims[i as usize];
            let lcd = p.kind_flags & 0xff == PrimKind::GlyphLcd as u32;
            // Subpixel glyphs draw with their own blend and no custom material.
            let (blend, constant, material) = if lcd && it.shows == 0 {
                let c = unpack_color(p.c0);
                let m = pool.xforms[p.xform as usize].modulate;
                (UiBlend::Lcd, std::array::from_fn(|k| c[k] * m[k]), 0)
            } else {
                (it.blend, [0.0; 4], it.material)
            };
            let blend = blend as u32;
            let fits = |b: &UiBatch| {
                p.texture == UI_NO_TEXTURE
                    || b.textures.contains(&p.texture)
                    || b.textures.contains(&UI_NO_TEXTURE)
            };
            let current = batches[start..].last().filter(|b| {
                b.blend == blend
                    && b.constant == constant
                    && b.material == material
                    && b.layer == it.layer
                    && shown == it.shows
                    && fits(b)
            });
            if current.is_none() {
                let mut textures = [UI_NO_TEXTURE; UI_BATCH_TEXTURES];
                if it.shows != 0 {
                    textures[0] = UI_LAYER_TEXTURE | it.shows;
                }
                shown = it.shows;
                batches.push(UiBatch {
                    first: order.len() as u32,
                    count: 0,
                    blend,
                    constant,
                    textures,
                    scale,
                    material,
                    layer: it.layer,
                    pad: 0,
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
