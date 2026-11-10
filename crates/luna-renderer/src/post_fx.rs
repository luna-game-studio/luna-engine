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
//! half on.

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
    /// neutral at 1 and `offset` at 0; `vignette` is off at 0.
    pub struct PostFxSettings {
        pub overrides: u32,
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
    }
}

impl PostFxSettings {
    /// The `overrides` bit of `bloom_intensity`, and so on, in field order.
    pub const BLOOM_INTENSITY: u32 = 1 << 0;
    pub const BLOOM_THRESHOLD: u32 = 1 << 1;
    pub const BLOOM_THRESHOLD_KNEE: u32 = 1 << 2;
    pub const BLOOM_CLAMP: u32 = 1 << 3;
    pub const BLOOM_BASE_MIX: u32 = 1 << 4;
    pub const BLOOM_HIGH_MIX: u32 = 1 << 5;
    pub const EXPOSURE: u32 = 1 << 6;
    pub const TONEMAP: u32 = 1 << 7;
    pub const SATURATION: u32 = 1 << 8;
    pub const CONTRAST: u32 = 1 << 9;
    pub const GAMMA: u32 = 1 << 10;
    pub const GAIN: u32 = 1 << 11;
    pub const OFFSET: u32 = 1 << 12;
    pub const VIGNETTE: u32 = 1 << 13;
    pub const VIGNETTE_SHAPE: u32 = 1 << 14;
    /// How many fields `overrides` can mark.
    pub const FIELD_COUNT: u32 = 15;
    /// Every field marked.
    pub const ALL: u32 = (1 << Self::FIELD_COUNT) - 1;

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
    };

    /// The neutral block with `fields` (each a `BLOOM_INTENSITY`-style bit) marked.
    pub fn overriding(fields: &[u32]) -> PostFxSettings {
        let mut settings = PostFxSettings::NEUTRAL;
        for &f in fields {
            settings.overrides |= f;
        }
        settings
    }
}

impl Default for PostFxSettings {
    fn default() -> Self {
        PostFxSettings::NEUTRAL
    }
}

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
            blend_radius: 10.0,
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
    /// Smallest of the box's world axis lengths, which turns a distance inside it into meters.
    min_scale: f32,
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
        let min_scale = scale.min_element().max(1e-6);
        let half = Vec3::from_array(volume.half_extents).abs();
        Entry {
            entity,
            volume,
            settings,
            world_to_box: pose.affine().inverse(),
            size: 8.0 * (half * scale).element_product(),
            min_scale,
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
        let local = self.world_to_box.transform_point3(eye);
        let half = Vec3::from_array(self.volume.half_extents).abs();
        let outside = (local.abs() - half).max(Vec3::ZERO);
        let distance = outside.length() * self.min_scale;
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
    /// Folds `other` into this block: the fields `other` marks, by `weight`, and its tone mapping
    /// mode once the weight reaches one half.
    fn blend(&mut self, other: &PostFxSettings, weight: f32) {
        let bit = |f: u32| other.overrides & f != 0;
        let lerp = |dst: &mut f32, src: f32, f: u32| {
            if bit(f) {
                *dst += (src - *dst) * weight;
            }
        };
        lerp(
            &mut self.bloom_intensity,
            other.bloom_intensity,
            Self::BLOOM_INTENSITY,
        );
        lerp(
            &mut self.bloom_threshold,
            other.bloom_threshold,
            Self::BLOOM_THRESHOLD,
        );
        lerp(
            &mut self.bloom_threshold_knee,
            other.bloom_threshold_knee,
            Self::BLOOM_THRESHOLD_KNEE,
        );
        lerp(&mut self.bloom_clamp, other.bloom_clamp, Self::BLOOM_CLAMP);
        lerp(
            &mut self.bloom_base_mix,
            other.bloom_base_mix,
            Self::BLOOM_BASE_MIX,
        );
        lerp(
            &mut self.bloom_high_mix,
            other.bloom_high_mix,
            Self::BLOOM_HIGH_MIX,
        );
        lerp(&mut self.exposure, other.exposure, Self::EXPOSURE);
        lerp(&mut self.saturation, other.saturation, Self::SATURATION);
        lerp(&mut self.contrast, other.contrast, Self::CONTRAST);
        lerp(&mut self.gamma, other.gamma, Self::GAMMA);
        lerp(&mut self.gain, other.gain, Self::GAIN);
        lerp(&mut self.offset, other.offset, Self::OFFSET);
        lerp(&mut self.vignette, other.vignette, Self::VIGNETTE);
        lerp(
            &mut self.vignette_shape,
            other.vignette_shape,
            Self::VIGNETTE_SHAPE,
        );
        if bit(Self::TONEMAP) && weight >= 0.5 {
            self.tonemap = other.tonemap;
        }
        self.overrides |= other.overrides;
    }
}

/// The project's default settings: the `luna.renderer` singleton's [`PostFxSettings`], or the
/// neutral block when it has none.
pub fn post_fx_defaults(registry: &Registry) -> PostFxSettings {
    registry
        .find_singleton(RENDERER)
        .and_then(|e| registry.get::<PostFxSettings>(e))
        .copied()
        .unwrap_or(PostFxSettings::NEUTRAL)
}

/// The settings a view at `eye` renders with, and how many volumes blended into them: the same
/// answer the frame draws with, for agents and tests.
pub fn post_fx_at(registry: &mut Registry, eye: [f32; 3]) -> (PostFxSettings, u32) {
    let defaults = post_fx_defaults(registry);
    let mut volumes = PostFxVolumes::default();
    volumes.sync(registry);
    volumes.resolve(defaults, Vec3::from_array(eye))
}
