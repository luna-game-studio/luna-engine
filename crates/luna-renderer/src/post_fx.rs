//! Post-process effects and the volumes that manage them.
//!
//! Effects read one settings block per view: the renderer's defaults folded with every
//! [`PostFxVolume`] that reaches that view's eye, in priority order. A volume changes only the
//! fields whose bit it sets in [`PostFxSettings::overrides`], so "make bloom louder here" does
//! not restate the rest of the look.
//!
//! Blend order: ascending [`PostFxVolume::priority`], then the larger box first, then the older
//! entity, which makes the tighter volume win and makes the answer deterministic. A bounded
//! volume is collected only while the eye is inside its box or within
//! [`PostFxVolume::blend_radius`] of it, fading in with the distance; [`PostFxSettings`] fields
//! that are not numbers (the tone mapping mode) take the volume's value from a weight of one
//! half on, except the grading table, which a volume that reaches the view replaces at any
//! weight while its weight fades it in.

use glam::{Affine3A, Vec3};
use luna_ecs::{ChangeFeed, ChangeLogKey, Entity, Poll, Registry, component};
use luna_scene::{GlobalTransform, RenderTransform, render_pose};

use crate::RENDERER;

component! {
    /// Post-process settings: what the renderer's effects do to the image. On the `luna.renderer`
    /// singleton this is the project's default block, which every view starts from; on an entity
    /// with a [`PostFxVolume`] it is what that volume blends in, field by field only where
    /// [`overrides`](Self::overrides) marks it.
    ///
    /// `overrides` holds the [`BLOOM_INTENSITY`](Self::BLOOM_INTENSITY) … `VIGNETTE_SHAPE` bits;
    /// it is ignored on the singleton, where every field is in effect. Bloom is off at
    /// `bloom_intensity` 0; `exposure` shifts exposure in EV steps of `2^exposure`; `tonemap` is 0
    /// ACES, 1 Neutral, 2 None; grading's `saturation`, `contrast`, `gamma` and `gain` are
    /// neutral at 1 and `offset` at 0; `vignette` is off at 0. Lengths on the screen
    /// (`grain_size`, `chromatic_aberration`, `dof_blur`, `motion_blur_max`) are shares of the
    /// frame's height. Depth of field is sharp over the `dof_region` meters centred on
    /// `dof_focus` and blurs over `dof_near` meters before that and `dof_far` meters after it.
    /// `motion_blur` is a shutter time in seconds (0 off). `grading_lut` names a [`Texture`] holding a
    /// colour-grading table: N slices of N x N texels side by side (N² wide, N high, 16 and 32 the
    /// usual sizes), red across a slice, green down it and blue from slice to slice, indexed by
    /// and holding colours encoded for the screen, as an image editor makes one; an image of
    /// another shape counts as none. It applies after the tone curve, mixed in by
    /// `grading_lut_weight` (0 to 1, 0 off). The table cannot blend: a volume that overrides it
    /// replaces it wherever the volume reaches, and its weight fades it in.
    ///
    /// [`Texture`]: crate::Texture
    pub struct PostFxSettings {
        pub overrides: u64,
        pub bloom_intensity: f32,
        pub bloom_threshold: f32,
        pub bloom_threshold_knee: f32,
        pub bloom_clamp: f32,
        pub bloom_base_mix: f32,
        pub bloom_high_mix: f32,
        pub exposure: f32,
        pub tonemap: u32,
        pub saturation: f32,
        pub contrast: f32,
        pub gamma: f32,
        pub gain: f32,
        pub offset: f32,
        pub vignette: f32,
        pub vignette_shape: f32,
        pub saturation_shadows: f32,
        pub contrast_shadows: f32,
        pub gamma_shadows: f32,
        pub gain_shadows: f32,
        pub offset_shadows: f32,
        pub saturation_midtones: f32,
        pub contrast_midtones: f32,
        pub gamma_midtones: f32,
        pub gain_midtones: f32,
        pub offset_midtones: f32,
        pub saturation_highlights: f32,
        pub contrast_highlights: f32,
        pub gamma_highlights: f32,
        pub gain_highlights: f32,
        pub offset_highlights: f32,
        pub shadows_max: f32,
        pub highlights_min: f32,
        pub grain: f32,
        pub grain_size: f32,
        pub grain_speed: f32,
        pub chromatic_aberration: f32,
        pub fade: f32,
        pub auto_exposure: f32,
        pub exposure_min: f32,
        pub exposure_max: f32,
        pub adapt_to_bright: f32,
        pub adapt_to_dark: f32,
        pub antialiasing: u32,
        pub dof_focus: f32,
        pub dof_region: f32,
        pub dof_near: f32,
        pub dof_far: f32,
        pub dof_blur: f32,
        pub ambient_occlusion: f32,
        pub ao_radius: f32,
        pub motion_vectors: u32,
        pub motion_blur: f32,
        pub motion_blur_max: f32,
        pub reflections: f32,
        pub reflection_distance: f32,
        pub reflection_roughness: f32,
        pub reflection_temporal: f32,
        pub grading_lut: Option<Entity>,
        pub grading_lut_weight: f32,
    }
}

impl PostFxSettings {
    /// The `overrides` bit of `bloom_intensity`, and so on, in field order.
    pub const BLOOM_INTENSITY: u64 = 1 << 0;
    pub const BLOOM_THRESHOLD: u64 = 1 << 1;
    pub const BLOOM_THRESHOLD_KNEE: u64 = 1 << 2;
    pub const BLOOM_CLAMP: u64 = 1 << 3;
    pub const BLOOM_BASE_MIX: u64 = 1 << 4;
    pub const BLOOM_HIGH_MIX: u64 = 1 << 5;
    pub const EXPOSURE: u64 = 1 << 6;
    pub const TONEMAP: u64 = 1 << 7;
    pub const SATURATION: u64 = 1 << 8;
    pub const CONTRAST: u64 = 1 << 9;
    pub const GAMMA: u64 = 1 << 10;
    pub const GAIN: u64 = 1 << 11;
    pub const OFFSET: u64 = 1 << 12;
    pub const VIGNETTE: u64 = 1 << 13;
    pub const VIGNETTE_SHAPE: u64 = 1 << 14;
    pub const SATURATION_SHADOWS: u64 = 1 << 15;
    pub const CONTRAST_SHADOWS: u64 = 1 << 16;
    pub const GAMMA_SHADOWS: u64 = 1 << 17;
    pub const GAIN_SHADOWS: u64 = 1 << 18;
    pub const OFFSET_SHADOWS: u64 = 1 << 19;
    pub const SATURATION_MIDTONES: u64 = 1 << 20;
    pub const CONTRAST_MIDTONES: u64 = 1 << 21;
    pub const GAMMA_MIDTONES: u64 = 1 << 22;
    pub const GAIN_MIDTONES: u64 = 1 << 23;
    pub const OFFSET_MIDTONES: u64 = 1 << 24;
    pub const SATURATION_HIGHLIGHTS: u64 = 1 << 25;
    pub const CONTRAST_HIGHLIGHTS: u64 = 1 << 26;
    pub const GAMMA_HIGHLIGHTS: u64 = 1 << 27;
    pub const GAIN_HIGHLIGHTS: u64 = 1 << 28;
    pub const OFFSET_HIGHLIGHTS: u64 = 1 << 29;
    pub const SHADOWS_MAX: u64 = 1 << 30;
    pub const HIGHLIGHTS_MIN: u64 = 1 << 31;
    pub const GRAIN: u64 = 1 << 32;
    pub const GRAIN_SIZE: u64 = 1 << 33;
    pub const GRAIN_SPEED: u64 = 1 << 34;
    pub const CHROMATIC_ABERRATION: u64 = 1 << 35;
    pub const FADE: u64 = 1 << 36;
    pub const AUTO_EXPOSURE: u64 = 1 << 37;
    pub const EXPOSURE_MIN: u64 = 1 << 38;
    pub const EXPOSURE_MAX: u64 = 1 << 39;
    pub const ADAPT_TO_BRIGHT: u64 = 1 << 40;
    pub const ADAPT_TO_DARK: u64 = 1 << 41;
    pub const ANTIALIASING: u64 = 1 << 42;
    pub const DOF_FOCUS: u64 = 1 << 43;
    pub const DOF_REGION: u64 = 1 << 44;
    pub const DOF_NEAR: u64 = 1 << 45;
    pub const DOF_FAR: u64 = 1 << 46;
    pub const DOF_BLUR: u64 = 1 << 47;
    pub const AMBIENT_OCCLUSION: u64 = 1 << 48;
    pub const AO_RADIUS: u64 = 1 << 49;
    pub const MOTION_VECTORS: u64 = 1 << 50;
    pub const MOTION_BLUR: u64 = 1 << 51;
    pub const MOTION_BLUR_MAX: u64 = 1 << 52;
    pub const REFLECTIONS: u64 = 1 << 53;
    pub const REFLECTION_DISTANCE: u64 = 1 << 54;
    pub const REFLECTION_ROUGHNESS: u64 = 1 << 55;
    pub const REFLECTION_TEMPORAL: u64 = 1 << 56;
    pub const GRADING_LUT: u64 = 1 << 57;
    pub const GRADING_LUT_WEIGHT: u64 = 1 << 58;
    /// How many fields `overrides` can mark.
    pub const FIELD_COUNT: u32 = 59;
    /// Every field marked.
    pub const ALL: u64 = (1 << 59) - 1;

    /// The block that changes nothing: bloom off, no exposure shift, ACES, neutral grading and
    /// vignette, and the effect parameters at the values the effects use once they are on.
    pub const NEUTRAL: PostFxSettings = PostFxSettings {
        overrides: 0,
        bloom_intensity: 0.0,
        bloom_threshold: 1.0,
        bloom_threshold_knee: 0.5,
        bloom_clamp: 3.0,
        bloom_base_mix: 0.6,
        bloom_high_mix: 1.0,
        exposure: 0.0,
        tonemap: 0,
        saturation: 1.0,
        contrast: 1.0,
        gamma: 1.0,
        gain: 1.0,
        offset: 0.0,
        vignette: 0.0,
        vignette_shape: 0.125,
        saturation_shadows: 1.0,
        contrast_shadows: 1.0,
        gamma_shadows: 1.0,
        gain_shadows: 1.0,
        offset_shadows: 0.0,
        saturation_midtones: 1.0,
        contrast_midtones: 1.0,
        gamma_midtones: 1.0,
        gain_midtones: 1.0,
        offset_midtones: 0.0,
        saturation_highlights: 1.0,
        contrast_highlights: 1.0,
        gamma_highlights: 1.0,
        gain_highlights: 1.0,
        offset_highlights: 0.0,
        shadows_max: 0.09,
        highlights_min: 0.5,
        grain: 0.0,
        // 1.6 pixels of a frame 1080 rows high.
        grain_size: 1.6 / 1080.0,
        grain_speed: 1.0,
        chromatic_aberration: 0.0,
        fade: 0.0,
        auto_exposure: 0.0,
        exposure_min: -6.0,
        exposure_max: 8.0,
        adapt_to_bright: 3.0,
        adapt_to_dark: 10.0,
        antialiasing: 0,
        dof_focus: 10.0,
        dof_region: 10.0,
        dof_near: 5.0,
        dof_far: 5.0,
        dof_blur: 0.0,
        ambient_occlusion: 0.0,
        ao_radius: 1.0,
        motion_vectors: 0,
        motion_blur: 0.0,
        // 24 pixels of a frame 1080 rows high.
        motion_blur_max: 24.0 / 1080.0,
        reflections: 0.0,
        reflection_distance: 8.0,
        reflection_roughness: 0.3,
        reflection_temporal: 0.0,
        grading_lut: None,
        grading_lut_weight: 0.0,
    };

    /// The neutral block with `fields` (each a `BLOOM_INTENSITY`-style bit) marked.
    pub fn overriding(fields: &[u64]) -> PostFxSettings {
        let mut settings = PostFxSettings::NEUTRAL;
        for &f in fields {
            settings.overrides |= f;
        }
        settings
    }
}

impl PostFxSettings {
    /// The block as JSON, for `render.stats`: every field but the mask, which only a volume
    /// needs. A test keeps this in step with the component's fields.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "bloom_intensity": self.bloom_intensity,
            "bloom_threshold": self.bloom_threshold,
            "bloom_threshold_knee": self.bloom_threshold_knee,
            "bloom_clamp": self.bloom_clamp,
            "bloom_base_mix": self.bloom_base_mix,
            "bloom_high_mix": self.bloom_high_mix,
            "exposure": self.exposure,
            "tonemap": self.tonemap,
            "saturation": self.saturation,
            "contrast": self.contrast,
            "gamma": self.gamma,
            "gain": self.gain,
            "offset": self.offset,
            "vignette": self.vignette,
            "vignette_shape": self.vignette_shape,
            "saturation_shadows": self.saturation_shadows,
            "contrast_shadows": self.contrast_shadows,
            "gamma_shadows": self.gamma_shadows,
            "gain_shadows": self.gain_shadows,
            "offset_shadows": self.offset_shadows,
            "saturation_midtones": self.saturation_midtones,
            "contrast_midtones": self.contrast_midtones,
            "gamma_midtones": self.gamma_midtones,
            "gain_midtones": self.gain_midtones,
            "offset_midtones": self.offset_midtones,
            "saturation_highlights": self.saturation_highlights,
            "contrast_highlights": self.contrast_highlights,
            "gamma_highlights": self.gamma_highlights,
            "gain_highlights": self.gain_highlights,
            "offset_highlights": self.offset_highlights,
            "shadows_max": self.shadows_max,
            "highlights_min": self.highlights_min,
            "grain": self.grain,
            "grain_size": self.grain_size,
            "grain_speed": self.grain_speed,
            "chromatic_aberration": self.chromatic_aberration,
            "fade": self.fade,
            "auto_exposure": self.auto_exposure,
            "exposure_min": self.exposure_min,
            "exposure_max": self.exposure_max,
            "adapt_to_bright": self.adapt_to_bright,
            "adapt_to_dark": self.adapt_to_dark,
            "antialiasing": self.antialiasing,
            "dof_focus": self.dof_focus,
            "dof_region": self.dof_region,
            "dof_near": self.dof_near,
            "dof_far": self.dof_far,
            "dof_blur": self.dof_blur,
            "ambient_occlusion": self.ambient_occlusion,
            "ao_radius": self.ao_radius,
            "motion_vectors": self.motion_vectors,
            "motion_blur": self.motion_blur,
            "motion_blur_max": self.motion_blur_max,
            "reflections": self.reflections,
            "reflection_distance": self.reflection_distance,
            "reflection_roughness": self.reflection_roughness,
            "reflection_temporal": self.reflection_temporal,
            "grading_lut": self.grading_lut.map(Entity::to_bits),
            "grading_lut_weight": self.grading_lut_weight,
        })
    }
}

impl Default for PostFxSettings {
    /// The neutral block at the exposure the default sky is tuned for: the sky lights at the
    /// radiance it is drawn with, and 0.6 EV down keeps a sunlit wall under it as bright as the
    /// rest of the renderer's look expects.
    fn default() -> Self {
        PostFxSettings {
            exposure: DEFAULT_EXPOSURE,
            ..PostFxSettings::NEUTRAL
        }
    }
}

/// The exposure a project starts from, in EV.
const DEFAULT_EXPOSURE: f32 = -0.6;

component! {
    /// Blends the [`PostFxSettings`] of the same entity into every view whose eye stands inside
    /// this box (or within `blend_radius` of it). The box is `half_extents` around the entity's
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
    settings: PostFxSettings,
    /// The box's world axes and corner position, inverted.
    world_to_box: Affine3A,
    /// World size of the box; breaks a tie in priority, larger first.
    size: f32,
    /// The box's world axis lengths, which turn a distance along its axes into meters.
    scale: Vec3,
}

impl Entry {
    fn new(
        entity: Entity,
        pose: GlobalTransform,
        volume: PostFxVolume,
        settings: PostFxSettings,
    ) -> Entry {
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
    /// The candidates of the last fold, kept to fold without allocating.
    candidates: Vec<(f32, Entry)>,
}

impl PostFxVolumes {
    /// Looks at the entities whose volume, settings or pose changed since the last call (every
    /// volume the first time, or after a log dropped entries).
    pub(crate) fn sync(&mut self, registry: &mut Registry) {
        let ids = [
            registry.register::<PostFxVolume>(),
            registry.register::<PostFxSettings>(),
            registry.register::<GlobalTransform>(),
            registry.register::<RenderTransform>(),
        ];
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
        let found = registry.get::<PostFxVolume>(entity).copied().zip(
            registry
                .get::<PostFxSettings>(entity)
                .copied()
                .zip(render_pose(registry, entity)),
        );
        let entry =
            found.map(|(volume, (settings, pose))| Entry::new(entity, pose, volume, settings));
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
    pub(crate) fn resolve(&mut self, defaults: PostFxSettings, eye: Vec3) -> (PostFxSettings, u32) {
        self.candidates.clear();
        self.candidates.extend(
            self.entries
                .iter()
                .filter_map(|e| Some((e.weight(eye)?, *e))),
        );
        self.candidates.sort_unstable_by(|a, b| a.1.order(&b.1));
        let mut settings = defaults;
        for (weight, entry) in &self.candidates {
            settings.blend(&entry.settings, *weight);
        }
        (settings, self.candidates.len() as u32)
    }
}

impl PostFxSettings {
    /// Folds `other` into this block: the fields `other` marks, by `weight`, its tone mapping
    /// mode once the weight reaches one half, and its grading table at any weight.
    fn blend(&mut self, other: &PostFxSettings, weight: f32) {
        macro_rules! lerp {
            ($($field:ident => $bit:ident),* $(,)?) => {
                $(
                    if other.overrides & Self::$bit != 0 {
                        // A full weight is an assignment, so a volume that fully wins is exact.
                        self.$field = match weight >= 1.0 {
                            true => other.$field,
                            false => self.$field + (other.$field - self.$field) * weight,
                        };
                    }
                )*
            };
        }
        lerp!(
            bloom_intensity => BLOOM_INTENSITY,
            bloom_threshold => BLOOM_THRESHOLD,
            bloom_threshold_knee => BLOOM_THRESHOLD_KNEE,
            bloom_clamp => BLOOM_CLAMP,
            bloom_base_mix => BLOOM_BASE_MIX,
            bloom_high_mix => BLOOM_HIGH_MIX,
            exposure => EXPOSURE,
            saturation => SATURATION,
            contrast => CONTRAST,
            gamma => GAMMA,
            gain => GAIN,
            offset => OFFSET,
            vignette => VIGNETTE,
            vignette_shape => VIGNETTE_SHAPE,
            saturation_shadows => SATURATION_SHADOWS,
            contrast_shadows => CONTRAST_SHADOWS,
            gamma_shadows => GAMMA_SHADOWS,
            gain_shadows => GAIN_SHADOWS,
            offset_shadows => OFFSET_SHADOWS,
            saturation_midtones => SATURATION_MIDTONES,
            contrast_midtones => CONTRAST_MIDTONES,
            gamma_midtones => GAMMA_MIDTONES,
            gain_midtones => GAIN_MIDTONES,
            offset_midtones => OFFSET_MIDTONES,
            saturation_highlights => SATURATION_HIGHLIGHTS,
            contrast_highlights => CONTRAST_HIGHLIGHTS,
            gamma_highlights => GAMMA_HIGHLIGHTS,
            gain_highlights => GAIN_HIGHLIGHTS,
            offset_highlights => OFFSET_HIGHLIGHTS,
            shadows_max => SHADOWS_MAX,
            highlights_min => HIGHLIGHTS_MIN,
            grain => GRAIN,
            grain_size => GRAIN_SIZE,
            grain_speed => GRAIN_SPEED,
            chromatic_aberration => CHROMATIC_ABERRATION,
            fade => FADE,
            auto_exposure => AUTO_EXPOSURE,
            exposure_min => EXPOSURE_MIN,
            exposure_max => EXPOSURE_MAX,
            adapt_to_bright => ADAPT_TO_BRIGHT,
            adapt_to_dark => ADAPT_TO_DARK,
            dof_focus => DOF_FOCUS,
            dof_region => DOF_REGION,
            dof_near => DOF_NEAR,
            dof_far => DOF_FAR,
            dof_blur => DOF_BLUR,
            ambient_occlusion => AMBIENT_OCCLUSION,
            ao_radius => AO_RADIUS,
            motion_blur => MOTION_BLUR,
            motion_blur_max => MOTION_BLUR_MAX,
            reflections => REFLECTIONS,
            reflection_distance => REFLECTION_DISTANCE,
            reflection_roughness => REFLECTION_ROUGHNESS,
            reflection_temporal => REFLECTION_TEMPORAL,
            grading_lut_weight => GRADING_LUT_WEIGHT,
        );
        // A table cannot lerp: the volume's replaces it wherever the volume reaches, and its
        // weight, which does lerp, fades it in.
        if other.overrides & Self::GRADING_LUT != 0 {
            self.grading_lut = other.grading_lut;
        }
        // Modes cannot lerp: the volume's wins from a weight of one half.
        if weight >= 0.5 {
            if other.overrides & Self::TONEMAP != 0 {
                self.tonemap = other.tonemap;
            }
            if other.overrides & Self::MOTION_VECTORS != 0 {
                self.motion_vectors = other.motion_vectors;
            }
            if other.overrides & Self::ANTIALIASING != 0 {
                self.antialiasing = other.antialiasing;
            }
        }
        self.overrides |= other.overrides;
    }
}

/// The project's default settings: the `luna.renderer` singleton's [`PostFxSettings`], or the
/// default block when it has none.
pub fn post_fx_defaults(registry: &Registry) -> PostFxSettings {
    registry
        .find_singleton(RENDERER)
        .and_then(|e| registry.get::<PostFxSettings>(e))
        .copied()
        .unwrap_or_default()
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
pub fn post_fx_at(registry: &mut Registry, eye: [f32; 3]) -> (PostFxSettings, u32) {
    let defaults = post_fx_defaults(registry);
    let mut volumes = PostFxVolumes::default();
    volumes.sync(registry);
    volumes.resolve(defaults, Vec3::from_array(eye))
}
