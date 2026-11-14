//! Post-process effects and the volumes that manage them.
//!
//! Effects read one [`PostFx`] per view: the renderer's defaults folded with every
//! [`PostFxVolume`] that reaches that view's eye, in priority order. The settings come in groups,
//! one component each ([`BloomSettings`], [`ExposureSettings`], ...). A group on a volume changes
//! only the settings whose `override_<setting>` it sets, so "make bloom louder here" does not
//! restate the rest of the look, and a volume holds only the groups it changes.
//!
//! Blend order: ascending [`PostFxVolume::priority`], then the larger box first, then the older
//! entity, which makes the tighter volume win and makes the answer deterministic. A bounded
//! volume is collected only while the eye is inside its box or within
//! [`PostFxVolume::blend_radius`] of it, fading in with the distance. Numbers blend by the
//! volume's weight; a mode (the tone mapping curve, the antialiasing) switches to the volume's
//! from a weight of one half, and the grading table switches wherever the volume reaches, at any
//! weight, while its weight, a number, fades it in.

use glam::{Affine3A, Vec3};
use luna_ecs::{
    ChangeFeed, ChangeLogKey, Component, ComponentDesc, ComponentId, Entity, Poll, Registry,
    component,
};
use luna_scene::{GlobalTransform, RenderTransform, render_pose};
use serde_json::{Map, Value};

use crate::RENDERER;

/// How one setting of a group folds a volume's value into the view's.
macro_rules! fold {
    // A number: by the weight, and exactly the volume's at a full weight.
    (blend, $to:expr, $from:expr, $weight:expr) => {
        $to = match $weight >= 1.0 {
            true => $from,
            false => $to + ($from - $to) * $weight,
        }
    };
    // A mode: the volume's from a weight of one half.
    (switch, $to:expr, $from:expr, $weight:expr) => {
        if $weight >= 0.5 {
            $to = $from;
        }
    };
    // What cannot blend and is faded by another setting: the volume's wherever it reaches.
    (replace, $to:expr, $from:expr, $weight:expr) => {
        $to = $from
    };
}

/// A setting as JSON, for `render.stats`.
trait ToJson {
    fn to_json(&self) -> Value;
}

impl ToJson for f32 {
    fn to_json(&self) -> Value {
        Value::from(*self)
    }
}

impl ToJson for u32 {
    fn to_json(&self) -> Value {
        Value::from(*self)
    }
}

impl ToJson for Option<Entity> {
    fn to_json(&self) -> Value {
        self.map_or(Value::Null, |e| Value::from(e.to_bits()))
    }
}

/// Declares a setting group: a component holding its settings and then, for each one, the
/// `override_<setting>` a volume sets to blend it. Each setting is `name / override_name: type =
/// neutral => how`, `how` one of the [`fold!`] rules; `default { .. }` gives the values a project
/// starts from where they are not the neutral ones.
macro_rules! settings_group {
    (
        $(#[$m:meta])*
        pub struct $name:ident {
            $($field:ident / $mark:ident : $ty:ty = $neutral:expr => $how:ident),* $(,)?
        }
        $(default { $($set:ident : $value:expr),* $(,)? })?
    ) => {
        component! {
            $(#[$m])*
            pub struct $name {
                $(pub $field: $ty,)*
                $(pub $mark: bool,)*
            }
        }

        impl $name {
            /// The settings that change nothing, none of them marked.
            pub const NEUTRAL: $name = $name {
                $($field: $neutral,)*
                $($mark: false,)*
            };

            /// Folds the settings `other` marks into these, by `weight`.
            fn blend(&mut self, other: &$name, weight: f32) {
                $(
                    if other.$mark {
                        fold!($how, self.$field, other.$field, weight);
                    }
                )*
            }

            /// Adds the settings, without their marks, to `out`.
            fn add_json(&self, out: &mut Map<String, Value>) {
                $(out.insert(stringify!($field).into(), self.$field.to_json());)*
            }
        }

        impl Default for $name {
            fn default() -> Self {
                $name {
                    $($($set: $value,)*)?
                    ..$name::NEUTRAL
                }
            }
        }
    };
}

settings_group! {
    /// Bloom: the light that spreads past an edge from the frame's brightest pixels. Off at
    /// `bloom_intensity` 0; otherwise what is brighter than `bloom_threshold` (a level of the scene
    /// as the adapted eye sees it), over a soft knee `bloom_threshold_knee`, capped at
    /// `bloom_clamp`, is blurred, its wide mips mixed by `bloom_base_mix` and its tight ones by
    /// `bloom_high_mix`.
    ///
    /// On the `luna.renderer` singleton this is the project's bloom, which every view starts from,
    /// and the `override_*` fields are ignored. On an entity with a [`PostFxVolume`] it is what
    /// that volume blends in: each setting only where its `override_<setting>` is true. Every
    /// setting group is read the same way.
    pub struct BloomSettings {
        bloom_intensity / override_bloom_intensity: f32 = 0.0 => blend,
        bloom_threshold / override_bloom_threshold: f32 = 1.0 => blend,
        bloom_threshold_knee / override_bloom_threshold_knee: f32 = 0.5 => blend,
        bloom_clamp / override_bloom_clamp: f32 = 3.0 => blend,
        bloom_base_mix / override_bloom_base_mix: f32 = 0.6 => blend,
        bloom_high_mix / override_bloom_high_mix: f32 = 1.0 => blend,
    }
}

settings_group! {
    /// Exposure: `exposure` is the artist's shift in EV steps of `2^exposure`, applied after the
    /// bloom. `auto_exposure` (0 off, 1 fully on) is how much of the eye's adaptation the view
    /// takes, an amount a volume blends like any number: the view measures its own frame and
    /// adapts towards putting middle grey on it, at `adapt_to_bright` per second while the scene
    /// got brighter and `adapt_to_dark` while it got darker, between `exposure_min` and
    /// `exposure_max` EV. Read and blended as [`BloomSettings`] is.
    pub struct ExposureSettings {
        exposure / override_exposure: f32 = 0.0 => blend,
        auto_exposure / override_auto_exposure: f32 = 0.0 => blend,
        exposure_min / override_exposure_min: f32 = -6.0 => blend,
        exposure_max / override_exposure_max: f32 = 8.0 => blend,
        adapt_to_bright / override_adapt_to_bright: f32 = 3.0 => blend,
        adapt_to_dark / override_adapt_to_dark: f32 = 10.0 => blend,
    }
    default {
        exposure: DEFAULT_EXPOSURE,
    }
}

settings_group! {
    /// Tone mapping and white balance. `tonemap` is the curve, 0 ACES, 1 Neutral, 2 None: a mode,
    /// so a volume switches it from a weight of one half instead of blending it. `white_temp` is
    /// the white the image is balanced for, in kelvin, as the setting of this name is in Flax and
    /// Unreal: the temperature of the light that should come out white. 6500 is neutral; a higher
    /// value warms the image and a lower one cools it, from 2000 up. `white_tint` is how far that
    /// white leans green (positive) or magenta (negative), from -1 to 1. Read and blended as
    /// [`BloomSettings`] is.
    pub struct ToneMappingSettings {
        tonemap / override_tonemap: u32 = 0 => switch,
        white_temp / override_white_temp: f32 = 6500.0 => blend,
        white_tint / override_white_tint: f32 = 0.0 => blend,
    }
}

settings_group! {
    /// Colour grading, in linear light. `saturation`, `contrast`, `gamma` and `gain` (neutral at 1)
    /// and `offset` (neutral at 0) grade the whole image, and the same five per tonal range
    /// (`*_shadows`, `*_midtones`, `*_highlights`), split by the luma before grading at
    /// `shadows_max` and `highlights_min`. `grading_lut` names a [`Texture`] holding a
    /// colour-grading table: N slices of N x N texels side by side (N² wide, N high, 16 and 32 the
    /// usual sizes), red across a slice, green down it and blue from slice to slice, indexed by
    /// and holding colours encoded for the screen, as an image editor makes one; an image of
    /// another shape counts as none. It applies after the tone curve, mixed in by
    /// `grading_lut_weight` (0 to 1, 0 off). The table cannot blend: a volume that overrides it
    /// switches to its own wherever the volume reaches, and its weight fades it in. Read and
    /// blended as [`BloomSettings`] is.
    ///
    /// [`Texture`]: crate::Texture
    pub struct ColorGradingSettings {
        saturation / override_saturation: f32 = 1.0 => blend,
        contrast / override_contrast: f32 = 1.0 => blend,
        gamma / override_gamma: f32 = 1.0 => blend,
        gain / override_gain: f32 = 1.0 => blend,
        offset / override_offset: f32 = 0.0 => blend,
        saturation_shadows / override_saturation_shadows: f32 = 1.0 => blend,
        contrast_shadows / override_contrast_shadows: f32 = 1.0 => blend,
        gamma_shadows / override_gamma_shadows: f32 = 1.0 => blend,
        gain_shadows / override_gain_shadows: f32 = 1.0 => blend,
        offset_shadows / override_offset_shadows: f32 = 0.0 => blend,
        saturation_midtones / override_saturation_midtones: f32 = 1.0 => blend,
        contrast_midtones / override_contrast_midtones: f32 = 1.0 => blend,
        gamma_midtones / override_gamma_midtones: f32 = 1.0 => blend,
        gain_midtones / override_gain_midtones: f32 = 1.0 => blend,
        offset_midtones / override_offset_midtones: f32 = 0.0 => blend,
        saturation_highlights / override_saturation_highlights: f32 = 1.0 => blend,
        contrast_highlights / override_contrast_highlights: f32 = 1.0 => blend,
        gamma_highlights / override_gamma_highlights: f32 = 1.0 => blend,
        gain_highlights / override_gain_highlights: f32 = 1.0 => blend,
        offset_highlights / override_offset_highlights: f32 = 0.0 => blend,
        shadows_max / override_shadows_max: f32 = 0.09 => blend,
        highlights_min / override_highlights_min: f32 = 0.5 => blend,
        grading_lut / override_grading_lut: Option<Entity> = None => replace,
        grading_lut_weight / override_grading_lut_weight: f32 = 0.0 => blend,
    }
}

settings_group! {
    /// What the camera adds to the image: `vignette` (off at 0) darkens the corners, narrowed by
    /// `vignette_shape`; `grain`, `grain_size` and `grain_speed` add animated film grain;
    /// `chromatic_aberration` reads red and blue apart towards the frame's edges; `fade` takes
    /// the frame to black; `lens_flare` (0 for none) is how strongly the sun blooms in the lens,
    /// ghosts strung along the line from the sun through the middle of the frame, drawn only
    /// while the sun is in view and nothing solid covers it. Lengths on the screen (`grain_size`,
    /// `chromatic_aberration`) are shares of the frame's height. Read and blended as
    /// [`BloomSettings`] is.
    pub struct CameraArtifactsSettings {
        vignette / override_vignette: f32 = 0.0 => blend,
        vignette_shape / override_vignette_shape: f32 = 0.125 => blend,
        grain / override_grain: f32 = 0.0 => blend,
        // 1.6 pixels of a frame 1080 rows high.
        grain_size / override_grain_size: f32 = 1.6 / 1080.0 => blend,
        grain_speed / override_grain_speed: f32 = 1.0 => blend,
        chromatic_aberration / override_chromatic_aberration: f32 = 0.0 => blend,
        fade / override_fade: f32 = 0.0 => blend,
        lens_flare / override_lens_flare: f32 = 0.0 => blend,
    }
}

settings_group! {
    /// Depth of field: off at `dof_blur` 0; otherwise sharp over the `dof_region` meters centred
    /// on `dof_focus`, blurring over `dof_near` meters before that and `dof_far` meters after it
    /// to a radius of `dof_blur` of the frame's height. Read and blended as [`BloomSettings`] is.
    pub struct DepthOfFieldSettings {
        dof_focus / override_dof_focus: f32 = 10.0 => blend,
        dof_region / override_dof_region: f32 = 10.0 => blend,
        dof_near / override_dof_near: f32 = 5.0 => blend,
        dof_far / override_dof_far: f32 = 5.0 => blend,
        dof_blur / override_dof_blur: f32 = 0.0 => blend,
    }
}

settings_group! {
    /// Motion blur: `motion_blur` is a shutter time in seconds (0 off), the smear at most
    /// `motion_blur_max` of the frame's height long. Read and blended as [`BloomSettings`] is.
    pub struct MotionBlurSettings {
        motion_blur / override_motion_blur: f32 = 0.0 => blend,
        // 24 pixels of a frame 1080 rows high.
        motion_blur_max / override_motion_blur_max: f32 = 24.0 / 1080.0 => blend,
    }
}

settings_group! {
    /// Antialiasing and sharpening. `antialiasing` is 0 off, 1 FXAA, 2 TAA: a mode, so a volume
    /// switches it from a weight of one half instead of blending it. `sharpen` is how hard the
    /// image is sharpened, 0 to leave it alone: by the scale-up pass, with one filter at every
    /// render scale, limited by the contrast around each pixel. Read and blended as
    /// [`BloomSettings`] is.
    pub struct AntialiasingSettings {
        antialiasing / override_antialiasing: u32 = 0 => switch,
        sharpen / override_sharpen: f32 = 0.0 => blend,
    }
}

settings_group! {
    /// Ambient occlusion: `ambient_occlusion` (0 off, 1 fully dark in a crevice) is how much of
    /// the indirect light the geometry within `ao_radius` meters of a pixel takes away. Read and
    /// blended as [`BloomSettings`] is.
    pub struct AmbientOcclusionSettings {
        ambient_occlusion / override_ambient_occlusion: f32 = 0.0 => blend,
        ao_radius / override_ao_radius: f32 = 1.0 => blend,
    }
}

settings_group! {
    /// Screen-space reflections: `reflections` (0 off) is how strongly what a reflected ray finds
    /// on the screen within `reflection_distance` meters replaces the environment, on surfaces
    /// smoother than `reflection_roughness`; `reflection_temporal` (0 off) is how much of the
    /// previous frame's reflection to keep, so the frames average one sample each into the
    /// lobe. Read and blended as [`BloomSettings`] is.
    pub struct ReflectionSettings {
        reflections / override_reflections: f32 = 0.0 => blend,
        reflection_distance / override_reflection_distance: f32 = 8.0 => blend,
        reflection_roughness / override_reflection_roughness: f32 = 0.3 => blend,
        reflection_temporal / override_reflection_temporal: f32 = 0.0 => blend,
    }
}

/// The exposure a project starts from, in EV: the neutral exposure at the level the default sky
/// is tuned for. The sky lights at the radiance it is drawn with, and 0.6 EV down keeps a sunlit
/// wall under it as bright as the rest of the renderer's look expects.
const DEFAULT_EXPOSURE: f32 = -0.6;

/// Declares [`PostFx`] over the setting groups.
macro_rules! post_fx {
    ($($group:ident: $ty:ident),* $(,)?) => {
        /// The settings one view renders with, a group of each: the `luna.renderer` singleton's
        /// groups folded with every volume that reaches the view's eye.
        #[derive(Clone, Copy, Debug, PartialEq, Default)]
        pub struct PostFx {
            $(pub $group: $ty,)*
        }

        impl PostFx {
            /// Every group at its neutral settings, none of them marked.
            pub const NEUTRAL: PostFx = PostFx {
                $($group: $ty::NEUTRAL,)*
            };

            /// The descriptor of each group's component.
            pub fn descriptors() -> Vec<ComponentDesc> {
                vec![$(<$ty as Component>::descriptor(),)*]
            }

            /// Every group's settings as one JSON object, without their marks, for
            /// `render.stats`.
            pub fn to_json(&self) -> Value {
                let mut out = Map::new();
                $(self.$group.add_json(&mut out);)*
                Value::Object(out)
            }

            /// Puts every group on `entity`.
            pub fn insert(&self, registry: &mut Registry, entity: Entity) {
                $(registry.insert(entity, (self.$group,));)*
            }

            /// Registers every group's component.
            pub(crate) fn register(registry: &mut Registry) -> Vec<ComponentId> {
                vec![$(registry.register::<$ty>(),)*]
            }

            /// Puts the groups `entity` lacks on it, at their defaults.
            pub(crate) fn complete(registry: &mut Registry, entity: Entity) {
                $(
                    if registry.get::<$ty>(entity).is_none() {
                        registry.insert(entity, ($ty::default(),));
                    }
                )*
            }

            /// `missing` with the groups `entity` holds in place of its own, and whether it holds
            /// any.
            fn of(registry: &Registry, entity: Entity, missing: PostFx) -> (PostFx, bool) {
                let (mut fx, mut any) = (missing, false);
                $(
                    if let Some(group) = registry.get::<$ty>(entity) {
                        fx.$group = *group;
                        any = true;
                    }
                )*
                (fx, any)
            }

            /// Folds what `other` marks into this, by `weight`.
            fn blend(&mut self, other: &PostFx, weight: f32) {
                $(self.$group.blend(&other.$group, weight);)*
            }
        }
    };
}

post_fx! {
    bloom: BloomSettings,
    exposure: ExposureSettings,
    tone_mapping: ToneMappingSettings,
    grading: ColorGradingSettings,
    artifacts: CameraArtifactsSettings,
    depth_of_field: DepthOfFieldSettings,
    motion_blur: MotionBlurSettings,
    antialiasing: AntialiasingSettings,
    ambient_occlusion: AmbientOcclusionSettings,
    reflections: ReflectionSettings,
}

component! {
    /// Blends the setting groups of the same entity ([`BloomSettings`] and the others of
    /// [`PostFx`]) into every view whose eye stands inside this box (or within `blend_radius` of
    /// it), each group only where it marks a setting. The box is `half_extents` around the entity's
    /// pose, its own axes included, so a rotated or scaled entity is a rotated or scaled box.
    ///
    /// `priority` orders overlapping volumes, the higher applying later; `bounded` false makes the
    /// volume reach every view regardless of the box; `blend_weight` (0 to 1) scales what it does,
    /// and `blend_radius` (meters outside the box) is how far out it starts to fade in.
    pub struct PostFxVolume {
        #[unit(m)]
        pub half_extents: [f32; 3],
        pub priority: i32,
        #[unit(m)]
        pub blend_radius: f32,
        pub blend_weight: f32,
        pub bounded: bool,
    }
}

impl Default for PostFxVolume {
    fn default() -> Self {
        PostFxVolume {
            half_extents: [10.0; 3],
            priority: 0,
            // Measured outside the box, as Unreal's is, and its default of one meter.
            blend_radius: 1.0,
            blend_weight: 1.0,
            bounded: true,
        }
    }
}

/// A volume as the fold sees it: its settings, its box, and the numbers the order and the weight
/// need, all worked out when the volume last changed.
#[derive(Clone, Copy)]
struct Entry {
    entity: Entity,
    volume: PostFxVolume,
    /// The groups the volume holds; the ones it lacks mark nothing.
    settings: PostFx,
    /// The box's world axes and corner position, inverted.
    world_to_box: Affine3A,
    /// World size of the box; breaks a tie in priority, larger first.
    size: f32,
    /// The box's world axis lengths, which turn a distance along its axes into meters.
    scale: Vec3,
}

impl Entry {
    fn new(entity: Entity, pose: GlobalTransform, volume: PostFxVolume, settings: PostFx) -> Entry {
        let (scale, _, _) = pose.to_scale_rotation_translation();
        let scale = scale.abs();
        let half = Vec3::from_array(volume.half_extents).abs();
        Entry {
            entity,
            volume,
            settings,
            world_to_box: pose.affine().inverse(),
            size: 8.0 * (half * scale).element_product(),
            scale,
        }
    }

    /// How much this volume counts for an eye at `eye`, or `None` when it does not reach it.
    fn weight(&self, eye: Vec3) -> Option<f32> {
        let weight = self.volume.blend_weight.clamp(0.0, 1.0);
        if weight <= 0.0 {
            return None;
        }
        if !self.volume.bounded {
            return Some(weight);
        }
        // A box flattened to nothing holds no eye, and its pose has no inverse to ask.
        if self.scale.min_element() <= 0.0 {
            return None;
        }
        let local = self.world_to_box.transform_point3(eye);
        let half = Vec3::from_array(self.volume.half_extents).abs();
        let outside = (local.abs() - half).max(Vec3::ZERO);
        let distance = (outside * self.scale).length();
        let radius = self.volume.blend_radius.max(0.0);
        let fade = if distance <= 0.0 {
            1.0
        } else if radius <= 0.0 {
            0.0
        } else {
            1.0 - distance / radius
        };
        let weight = fade * weight;
        (weight > 0.0).then_some(weight)
    }

    /// Ascending: lower priority first, then the larger box, then the older entity.
    fn order(&self, other: &Entry) -> std::cmp::Ordering {
        self.volume
            .priority
            .cmp(&other.volume.priority)
            .then(other.size.total_cmp(&self.size))
            .then(self.entity.cmp(&other.entity))
    }
}

/// Every volume of the Registry, followed from its change logs: a frame reads the volumes that
/// changed, not all of them.
#[derive(Default)]
pub(crate) struct PostFxVolumes {
    entries: Vec<Entry>,
    logs: ChangeFeed,
    /// The weights and entries of the last fold's candidates, kept to fold without allocating.
    candidates: Vec<(f32, usize)>,
}

impl PostFxVolumes {
    /// Looks at the entities whose volume, settings or pose changed since the last call (every
    /// volume the first time, or after a log dropped entries).
    pub(crate) fn sync(&mut self, registry: &mut Registry) {
        let mut ids = PostFx::register(registry);
        ids.extend([
            registry.register::<PostFxVolume>(),
            registry.register::<GlobalTransform>(),
            registry.register::<RenderTransform>(),
        ]);
        let changed = match self.logs.poll(registry, |_| {
            ids.iter().map(|&id| ChangeLogKey::Component(id)).collect()
        }) {
            Poll::Changed(changed) => changed,
            Poll::Nothing => return,
            Poll::Missed => {
                let mut all: Vec<Entity> = self.entries.iter().map(|e| e.entity).collect();
                registry
                    .query::<(Entity, &PostFxVolume)>()
                    .for_each(registry, |(e, _)| all.push(e));
                all.sort_unstable();
                all.dedup();
                all
            }
        };
        for entity in changed {
            self.update(registry, entity);
        }
    }

    fn update(&mut self, registry: &Registry, entity: Entity) {
        // A volume without a group blends nothing and is not counted.
        let (settings, any) = PostFx::of(registry, entity, PostFx::NEUTRAL);
        let found = (registry.get::<PostFxVolume>(entity).copied())
            .filter(|_| any)
            .zip(render_pose(registry, entity));
        let entry = found.map(|(volume, pose)| Entry::new(entity, pose, volume, settings));
        match (self.entries.iter().position(|e| e.entity == entity), entry) {
            (Some(i), Some(e)) => self.entries[i] = e,
            (Some(i), None) => {
                self.entries.swap_remove(i);
            }
            (None, Some(e)) => self.entries.push(e),
            (None, None) => {}
        }
    }

    /// The settings a view at `eye` renders with, and how many volumes blended into them.
    pub(crate) fn resolve(&mut self, defaults: PostFx, eye: Vec3) -> (PostFx, u32) {
        let entries = &self.entries;
        self.candidates.clear();
        self.candidates
            .extend((entries.iter().enumerate()).filter_map(|(i, e)| Some((e.weight(eye)?, i))));
        self.candidates
            .sort_unstable_by(|a, b| entries[a.1].order(&entries[b.1]));
        let mut settings = defaults;
        for &(weight, i) in &self.candidates {
            settings.blend(&entries[i].settings, weight);
        }
        (settings, self.candidates.len() as u32)
    }
}

/// The project's default settings: the setting groups on the `luna.renderer` singleton, each
/// group it lacks at its default.
pub fn post_fx_defaults(registry: &Registry) -> PostFx {
    match registry.find_singleton(RENDERER) {
        Some(e) => PostFx::of(registry, e, PostFx::default()).0,
        None => PostFx::default(),
    }
}

/// The exposure shift in EV that puts middle grey (0.18) on a scene whose average luminance is
/// `average`, between `min_ev` and `max_ev` (the eye adaptation's limits; the order does not
/// matter). Eye adaptation runs this rule on the GPU, with the frame's log-average as `average`;
/// this is its mirror for tests.
pub fn target_exposure(average: f32, min_ev: f32, max_ev: f32) -> f32 {
    let target = (0.18 / average.max(1e-4)).log2();
    target.clamp(min_ev.min(max_ev), min_ev.max(max_ev))
}

/// One step of eye adaptation from `current` toward `target`: an exponential approach that uses
/// `to_bright` as its speed while the scene got brighter (the exposure falls) and `to_dark` while
/// it got darker (the exposure rises), `dt` seconds after the last step. Eye adaptation runs this
/// rule on the GPU; this is its mirror for tests.
pub fn adapt_exposure(current: f32, target: f32, to_bright: f32, to_dark: f32, dt: f32) -> f32 {
    let speed = if target > current { to_dark } else { to_bright };
    let step = 1.0 - (-dt.max(0.0) * speed.max(0.0)).exp();
    current + (target - current) * step
}

/// The settings a view at `eye` renders with, and how many volumes blended into them: the same
/// answer the frame draws with, for agents and tests.
pub fn post_fx_at(registry: &mut Registry, eye: [f32; 3]) -> (PostFx, u32) {
    let defaults = post_fx_defaults(registry);
    let mut volumes = PostFxVolumes::default();
    volumes.sync(registry);
    volumes.resolve(defaults, Vec3::from_array(eye))
}
