//! The `luna.scene` module: an entity's local [`Transform`], its world-space [`GlobalTransform`]
//! propagated down the core hierarchy, [`Visibility`] inherited the same way, and
//! [`RenderTransform`], which blends the last two fixed steps of an [`Interpolated`] entity.
//!
//! Propagation reads the change logs of `Transform`, `Hierarchy` and `Visibility` and rewalks
//! the subtrees below the entities they name; it runs as `luna.scene.propagate` in the `Fixed`
//! stage after `fixed.gameplay` and physics' sync-out, and again in `PostUpdate`, sharing one
//! set of cursors, so a frame in which nothing moved writes nothing.
//!
//! The crate also holds the `luna.assets` module ([`AssetsModule`]), whose assets scenes name by
//! [`AssetId`].

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

mod api;
mod asset_ref;
mod assets;
mod cache;
mod contract;
mod cook;
mod database;
mod import;
mod index;
mod luna_text;
mod modules;
mod pack;
mod residency;
mod scene;
mod text;

pub use api::{
    CodecName, Empty, Instantiate, Load, Root, SCENE_BLOB, Save, codec_api, codecs, scene_api,
};
pub use asset_ref::ASSET_REFS_BLOB;
pub use assets::{
    ASSETS, Asset, AssetEntity, AssetKey, AssetPath, AssetSettings, AssetsModule, DEPS_BLOB,
    IMPORT_ERROR_BLOB, Import, ImporterName, KEEP_CHARS_BLOB, KindName, LACKING_CHARS_BLOB, Mount,
    PROJECT_BLOB, REMAPS_BLOB, SOURCE_BLOB, WATCH, assets_api, importer_api, register_kind,
};
pub use contract::{CODECS_BLOB, CONTRACTS_BLOB};
pub use cook::{Cooked, INTL_DATA, Lacking, Package, PackedFont, base_set, cook};
pub use database::{
    DrawnCharacters, FileSource, NamedAsset, ProjectCheck, asset_path, check_packed_project, find,
    find_path, importer_name, index_revision, keep_characters, load_asset, load_path, mount,
    named_asset, project_file_source, project_files,
};
pub use modules::{
    Form, ModuleSection, library_cpu_file, library_cpu_refused, library_dir, library_file,
    module_sections,
};
pub use pack::{Pack, PackEntry, Packed, write_pack};
pub use residency::{
    AssetResidency, DeclaredBlobs, PAYLOAD_BLOB, Preload, RESIDENCY, entity_blob, holding_blob,
};
pub use scene::{
    AssetId, BlobRef, Codecs, DECODE, ENCODE, Name, PrefabInstance, VALUE_BLOB, instantiate, load,
    save,
};
pub use text::{KINDS_BLOB, read_scene, write_scene};

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use glam::{Affine3A, Mat4, Quat, Vec3};
use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{
    CORE, ChangeFeed, ChangeLogKey, Component, Entity, FIXED_ANCHOR, FixedTime, Hierarchy, Poll,
    QueryState, Registry, Stage, SystemDesc, component,
};

/// Name of the scene module.
pub const SCENE: &str = "luna.scene";
/// Label of the propagation systems (in `Fixed` and in `PostUpdate`).
pub const PROPAGATE: &str = "luna.scene.propagate";
/// Label of the interpolation system (`PostUpdate`, after propagation).
pub const INTERPOLATE: &str = "luna.scene.interpolate";
/// Label of physics' write-back, which `Fixed` propagation runs after.
const PHYSICS_SYNC_OUT: &str = "luna.physics.sync_out";

component! {
    /// Position, orientation (quaternion xyzw) and scale of an entity relative to its parent, or
    /// to the world for a root.
    pub struct Transform {
        #[unit(m)]
        pub translation: [f32; 3],
        pub rotation: [f32; 4],
        pub scale: [f32; 3],
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        translation: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
    };

    pub fn from_translation(translation: [f32; 3]) -> Self {
        Transform {
            translation,
            ..Self::IDENTITY
        }
    }

    /// A pose at the origin turned so that its own -Z, the way a camera looks and a light
    /// shines, points along `direction`. A direction of no length leaves it unturned.
    pub fn looking_along(direction: [f32; 3]) -> Self {
        let direction = Vec3::from_array(direction).normalize_or(Vec3::NEG_Z);
        Transform {
            rotation: Quat::from_rotation_arc(Vec3::NEG_Z, direction).to_array(),
            ..Self::IDENTITY
        }
    }

    pub fn affine(&self) -> Affine3A {
        Affine3A::from_scale_rotation_translation(
            Vec3::from_array(self.scale),
            Quat::from_array(self.rotation),
            Vec3::from_array(self.translation),
        )
    }

    pub fn world_from_local(&self) -> Mat4 {
        Mat4::from(self.affine())
    }

    /// Largest absolute axis scale: what errors and bounding radii are scaled by.
    pub fn max_scale(&self) -> f32 {
        Vec3::from_array(self.scale).abs().max_element()
    }
}

/// Defines an affine pose component written only by `luna.scene`.
macro_rules! pose {
    ($(#[$m:meta])* $name:ident) => {
        component! {
            $(#[$m])*
            pub struct $name {
                pub x_axis: [f32; 3],
                pub y_axis: [f32; 3],
                pub z_axis: [f32; 3],
                pub translation: [f32; 3],
            }
            flags: OUTPUT
        }

        impl Default for $name {
            fn default() -> Self {
                Self::from_affine(Affine3A::IDENTITY)
            }
        }

        impl $name {
            pub fn from_affine(a: Affine3A) -> Self {
                $name {
                    x_axis: a.matrix3.x_axis.to_array(),
                    y_axis: a.matrix3.y_axis.to_array(),
                    z_axis: a.matrix3.z_axis.to_array(),
                    translation: a.translation.to_array(),
                }
            }

            pub fn affine(&self) -> Affine3A {
                Affine3A::from_cols(
                    Vec3::from_array(self.x_axis).into(),
                    Vec3::from_array(self.y_axis).into(),
                    Vec3::from_array(self.z_axis).into(),
                    Vec3::from_array(self.translation).into(),
                )
            }

            pub fn world_from_local(&self) -> Mat4 {
                Mat4::from(self.affine())
            }

            /// Scale, rotation and translation; exact unless a non-uniform scale above a rotated
            /// child shears it.
            pub fn to_scale_rotation_translation(&self) -> (Vec3, Quat, Vec3) {
                self.affine().to_scale_rotation_translation()
            }

            /// Length of the longest axis: what errors and bounding radii are scaled by.
            pub fn max_scale(&self) -> f32 {
                [self.x_axis, self.y_axis, self.z_axis]
                    .map(|a| Vec3::from_array(a).length())
                    .into_iter()
                    .fold(0.0, f32::max)
            }
        }
    };
}

pose! {
    /// Where an entity is in the world: its parent's `GlobalTransform` times its `Transform` (its
    /// `Transform` for a root, or under a parent without one), as the columns of an affine
    /// matrix. Written by `luna.scene` only.
    GlobalTransform
}

pose! {
    /// Where an [`Interpolated`] entity is drawn: its `GlobalTransform` of the previous fixed
    /// step blended toward the last one by `FixedTime.alpha`. Written by `luna.scene` only.
    RenderTransform
}

component! {
    /// Whether an entity is shown. A hidden entity hides its whole subtree; an entity without
    /// `Visibility` counts as visible.
    pub struct Visibility {
        pub visible: bool,
    }
}

impl Default for Visibility {
    fn default() -> Self {
        Visibility { visible: true }
    }
}

component! {
    /// Whether an entity with a `Transform` is shown: it and every ancestor with a `Transform` are
    /// visible. Written by `luna.scene` only.
    pub struct InheritedVisibility {
        pub visible: bool,
    }
    flags: OUTPUT
}

component! {
    /// Marks an entity moved in the `Fixed` stage whose drawn pose, [`RenderTransform`], blends
    /// its last two fixed steps.
    pub struct Interpolated {}
}

/// Where `e` is drawn: its [`RenderTransform`] when it has one, else its [`GlobalTransform`].
pub fn render_pose(registry: &Registry, e: Entity) -> Option<GlobalTransform> {
    match registry.get::<RenderTransform>(e) {
        Some(r) => Some(GlobalTransform::from_affine(r.affine())),
        None => registry.get::<GlobalTransform>(e).copied(),
    }
}

/// The `luna.scene` static module.
pub struct SceneModule;

/// What the module's systems share.
#[derive(Default)]
struct State {
    /// The change logs of `Transform`, `Hierarchy` and `Visibility`, and where propagation
    /// stopped reading them; its first poll looks at every entity.
    feed: ChangeFeed,
    /// `GlobalTransform` of each interpolated entity after the previous and the last fixed step.
    steps: HashMap<Entity, (GlobalTransform, GlobalTransform)>,
}

type Interpolating = QueryState<(Entity, &'static GlobalTransform)>;

#[cfg(feature = "module")]
impl Module for SceneModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(SCENE, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-scene/docs")
            .provides_label(PROPAGATE)
            .provides_label(INTERPOLATE)
            .contract_components(&[
                Transform::NAME,
                GlobalTransform::NAME,
                RenderTransform::NAME,
                Visibility::NAME,
                InheritedVisibility::NAME,
                Interpolated::NAME,
                AssetId::NAME,
                Name::NAME,
                PrefabInstance::NAME,
            ])
            .contract_blobs(&[SCENE_BLOB, VALUE_BLOB, CODECS_BLOB])
            .provides_api(scene_api::NAME, 0)
            .provides_api(codec_api::NAME, 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-scene/docs")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        let hierarchy = registry.register::<Hierarchy>();
        let transform = registry.register::<Transform>();
        let visibility = registry.register::<Visibility>();
        let global = registry.register::<GlobalTransform>();
        let inherited = registry.register::<InheritedVisibility>();
        registry.register::<RenderTransform>();
        let interpolated = registry.register::<Interpolated>();

        let propagate_desc = |stage, after: &[&str]| {
            let mut d = SystemDesc::new(PROPAGATE, stage);
            d.labels = vec![PROPAGATE.into()];
            d.after = after.iter().map(|a| a.to_string()).collect();
            d.reads = vec![hierarchy, transform, visibility];
            d.writes = vec![global, inherited];
            d
        };
        let state = Arc::new(Mutex::new(State::default()));

        let mut fixed = propagate_desc(Stage::Fixed, &[FIXED_ANCHOR, PHYSICS_SYNC_OUT]);
        fixed.query.with = vec![interpolated];
        let s = state.clone();
        ctx.system(fixed, move |registry, q: &mut Interpolating| {
            let mut state = s.lock().unwrap_or_else(PoisonError::into_inner);
            propagate(registry, &mut state);
            capture_step(registry, &mut state, q);
        })?;

        let s = state.clone();
        ctx.system(
            propagate_desc(Stage::PostUpdate, &[]),
            move |registry, _: &mut QueryState<()>| {
                propagate(
                    registry,
                    &mut s.lock().unwrap_or_else(PoisonError::into_inner),
                );
            },
        )?;

        let mut interpolate_desc = SystemDesc::new(INTERPOLATE, Stage::PostUpdate);
        interpolate_desc.labels = vec![INTERPOLATE.into()];
        interpolate_desc.after = vec![PROPAGATE.into()];
        interpolate_desc.query.with = vec![interpolated];
        // Exclusive because `FixedTime` may not be registered yet, so its read cannot be declared;
        // registering it here would make this module its owner.
        interpolate_desc.exclusive = true;
        ctx.system(interpolate_desc, move |registry, q: &mut Interpolating| {
            interpolate(
                registry,
                &mut state.lock().unwrap_or_else(PoisonError::into_inner),
                q,
            );
        })?;
        api::provide(ctx)
    }
}

/// Entities whose `Transform`, `Hierarchy` or `Visibility` changed since the last run, each
/// once; every entity with a `Transform` or a `GlobalTransform` when the logs cannot tell.
fn dirty(registry: &mut Registry, state: &mut State) -> Vec<Entity> {
    let mut seen = HashSet::new();
    let read = state.feed.poll(registry, |w| {
        [
            w.register::<Transform>(),
            w.register::<Hierarchy>(),
            w.register::<Visibility>(),
        ]
        .map(ChangeLogKey::Component)
        .to_vec()
    });
    match read {
        Poll::Changed(dirty) => return dirty,
        Poll::Nothing => return Vec::new(),
        Poll::Missed => {}
    }
    let mut all = Vec::new();
    registry
        .query::<(Entity, &Transform)>()
        .for_each(registry, |(e, _)| all.push(e));
    registry
        .query::<(Entity, &GlobalTransform)>()
        .for_each(registry, |(e, _)| all.push(e));
    seen.clear();
    all.retain(|e| seen.insert(*e));
    all
}

/// Recomputes `GlobalTransform` and `InheritedVisibility` of every changed entity and its
/// subtree, writing only the values that differ.
fn propagate(registry: &mut Registry, state: &mut State) {
    let dirty = dirty(registry, state);
    let set: HashSet<Entity> = dirty.iter().copied().collect();
    let mut walk = Vec::new();
    for e in dirty {
        // shortcut: a link edit logs the parent too, so its whole subtree is rewalked; track
        // which link changed if attaching under wide parents shows up in profiles.
        if !registry.contains(e) || registry.ancestors(e).any(|a| set.contains(&a)) {
            continue;
        }
        walk.clear();
        walk.push(e);
        walk.extend(registry.descendants(e));
        for &n in &walk {
            update(registry, n);
        }
    }
}

/// Recomputes `n` from its `Transform`, `Visibility` and its parent's results.
fn update(registry: &mut Registry, n: Entity) {
    let Some(local) = registry.get::<Transform>(n).copied() else {
        if registry.get::<GlobalTransform>(n).is_some() {
            registry.remove::<GlobalTransform>(n);
        }
        if registry.get::<InheritedVisibility>(n).is_some() {
            registry.remove::<InheritedVisibility>(n);
        }
        return;
    };
    let parent = registry.parent(n);
    let parent_global = parent
        .and_then(|p| registry.get::<GlobalTransform>(p))
        .map_or(Affine3A::IDENTITY, GlobalTransform::affine);
    let parent_visible = parent
        .and_then(|p| registry.get::<InheritedVisibility>(p))
        .is_none_or(|v| v.visible);
    let visible = parent_visible && registry.get::<Visibility>(n).is_none_or(|v| v.visible);
    set(
        registry,
        n,
        GlobalTransform::from_affine(parent_global * local.affine()),
    );
    set(registry, n, InheritedVisibility { visible });
}

/// Writes `value` into `e` unless it already holds it, so unchanged rows stay out of the logs.
fn set<T: Component + PartialEq>(registry: &mut Registry, e: Entity, value: T) {
    match registry.get::<T>(e) {
        Some(old) if *old == value => {}
        Some(_) => *registry.get_mut::<T>(e).unwrap() = value,
        None => {
            registry.insert(e, (value,));
        }
    }
}

/// After a fixed step: the last step's pose of each interpolated entity becomes its previous one.
fn capture_step(registry: &mut Registry, state: &mut State, q: &mut Interpolating) {
    q.for_each(registry, |(e, g)| {
        let step = state.steps.entry(e).or_insert((*g, *g));
        *step = (step.1, *g);
    });
}

/// Writes each interpolated entity's `RenderTransform`: its last two fixed steps blended by
/// `FixedTime.alpha`, or its `GlobalTransform` when that changed outside the fixed step.
fn interpolate(registry: &mut Registry, state: &mut State, q: &mut Interpolating) {
    let alpha = registry
        .find_singleton(CORE)
        .and_then(|c| registry.get::<FixedTime>(c))
        .map_or(1.0, |t| t.alpha as f32);
    let mut poses = Vec::new();
    q.for_each(registry, |(e, g)| poses.push((e, *g)));
    for &(e, g) in &poses {
        let step = state.steps.entry(e).or_insert((g, g));
        if step.1 != g {
            *step = (g, g);
        }
        let pose = blend(&step.0, &step.1, alpha);
        set(registry, e, RenderTransform::from_affine(pose));
    }
    // Entities that stopped being interpolated lose their RenderTransform.
    let live: HashSet<Entity> = poses.iter().map(|p| p.0).collect();
    state.steps.retain(|e, _| {
        let keep = live.contains(e);
        if !keep && registry.get::<RenderTransform>(*e).is_some() {
            registry.remove::<RenderTransform>(*e);
        }
        keep
    });
}

fn blend(a: &GlobalTransform, b: &GlobalTransform, t: f32) -> Affine3A {
    if a == b {
        return b.affine();
    }
    let (sa, ra, ta) = a.to_scale_rotation_translation();
    let (sb, rb, tb) = b.to_scale_rotation_translation();
    Affine3A::from_scale_rotation_translation(sa.lerp(sb, t), ra.slerp(rb, t), ta.lerp(tb, t))
}
