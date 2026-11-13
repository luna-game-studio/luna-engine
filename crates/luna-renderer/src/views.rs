//! Cameras and lights as the renderer keeps them, followed from the Registry's change logs: only
//! entities whose camera, light, pose or visibility changed are looked at, and only changed
//! lights are written to the GPU.

use std::collections::{BTreeMap, HashMap};

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use luna_ecs::{ChangeFeed, ChangeLogKey, Entity, Poll, Registry};
use luna_scene::{GlobalTransform, InheritedVisibility, RenderTransform, render_pose};

use crate::{Camera, Decal, DirectionalLight, PointLight, Probe, SpotLight};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable)]
pub(crate) struct LightGpu {
    /// Direction the light travels with w = 0, or a point light's position with w = 1, or a spot's
    /// position with w = 2.
    pub position: [f32; 4],
    /// Radiance scale; w is a point or spot light's range.
    pub color: [f32; 4],
    /// A spot light's direction with the cosine of its outer angle in w. A directional light has
    /// no cone and keeps the range of its shadow here: x how far from the eye it reaches, in
    /// meters, y the share of that distance it fades out over, z the share of a cascade's range
    /// that fades into the next cascade. Zero for a point light.
    pub cone: [f32; 4],
    /// The shadow the light casts: x its strength, which is 0 for a light that casts none, y
    /// meters of depth added to the bias. Then z, the cosine of a spot's inner angle, which has no
    /// lane left beside the outer one.
    pub shadow: [f32; 4],
}

/// A box that repaints what is inside it, as the lighting pass reads it.
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct DecalGpu {
    /// A world point mapped into the box's own space, where the box is the unit cube.
    pub local_from_world: [f32; 16],
    /// rgb the surface becomes, a how much of it is the decal.
    pub color: [f32; 4],
    /// xyz the box's outward axis in world space, w how far a surface may face away from it.
    pub axis: [f32; 4],
    /// x which [`crate::DecalMode`] the decal lands with, y the image layer it projects, which is
    /// `NO_LAYER` for a flat colour.
    pub params: [f32; 4],
}

impl DecalGpu {
    /// The box a decal's pose places, with its scale as the half extents. `layer` is the decal
    /// image it projects, `NO_LAYER` when it is a flat colour.
    pub fn of(pose: &GlobalTransform, decal: &Decal, layer: u32) -> Self {
        // `NO_LAYER` is the same sentinel the material rows use for an absent texture.
        const NO_LAYER: u32 = u32::MAX;
        let (scale, rotation, translation) = pose.to_scale_rotation_translation();
        let half = scale.abs().max(glam::Vec3::splat(1e-4));
        let world_from_local =
            glam::Mat4::from_scale_rotation_translation(half, rotation, translation);
        // The axis the decal projects along is the box's own +Z, in world space.
        let axis = (rotation * glam::Vec3::Z).normalize_or(glam::Vec3::Z);
        DecalGpu {
            local_from_world: world_from_local.inverse().to_cols_array(),
            color: decal.color,
            axis: [
                axis.x,
                axis.y,
                axis.z,
                decal.normal_threshold.clamp(-1.0, 1.0),
            ],
            params: [
                decal.mode.min(2) as f32,
                match layer {
                    NO_LAYER => -1.0,
                    _ => layer as f32,
                },
                0.0,
                0.0,
            ],
        }
    }
}

/// A sphere that carries an environment, as the reflection pass reads it.
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct ProbeGpu {
    /// xyz the centre, w the radius.
    pub centre: [f32; 4],
    /// rgb the radiance it carries, a how much of the radius fades into a neighbour.
    pub color: [f32; 4],
}

impl ProbeGpu {
    pub fn of(pose: &GlobalTransform, probe: &Probe) -> Self {
        let (scale, _, translation) = pose.to_scale_rotation_translation();
        ProbeGpu {
            centre: [
                translation.x,
                translation.y,
                translation.z,
                scale.max_element().abs().max(1e-4),
            ],
            color: [
                probe.color[0],
                probe.color[1],
                probe.color[2],
                probe.blend.clamp(0.0, 1.0),
            ],
        }
    }
}

/// The environment a point sees from the probes around it: the colour, and how much of it there is
/// against the sky it fades into. `None` outside every probe, where a reflection has only the sky.
///
/// A probe's weight is full at its centre and falls to zero at its radius, and `blend` narrows the
/// part of that fall which does the mixing. The coverage is the largest weight, so a reflection that
/// mixes the result with the sky sees a probe fade into it at the radius instead of stopping at it.
///
/// This is the reference the reflection shader mirrors. The shader cannot call it, so its own copy
/// is what a frame runs and nothing checks the two agree -- which is why this one is kept and
/// measured: the properties below are stated once, precisely, against code that can be tested.
#[cfg(test)]
pub(crate) fn probe_environment(probes: &[ProbeGpu], point: Vec3) -> Option<([f32; 3], f32)> {
    let mut sum = Vec3::ZERO;
    let mut total = 0.0f32;
    let mut coverage = 0.0f32;
    for p in probes {
        let centre = Vec3::new(p.centre[0], p.centre[1], p.centre[2]);
        let radius = p.centre[3].max(1e-4);
        let d = (point - centre).length() / radius;
        if d >= 1.0 {
            continue;
        }
        let band = p.color[3].max(1e-4);
        let edge = ((1.0 - d) / band).clamp(0.0, 1.0);
        let weight = edge * edge;
        if weight <= 0.0 {
            continue;
        }
        sum += Vec3::new(p.color[0], p.color[1], p.color[2]) * weight;
        total += weight;
        coverage = coverage.max(weight);
    }
    if total <= 0.0 {
        return None;
    }
    let mixed = sum / total;
    Some(([mixed.x, mixed.y, mixed.z], coverage))
}

impl LightGpu {
    pub fn is_directional(&self) -> bool {
        self.position[3] == 0.0
    }

    pub fn is_spot(&self) -> bool {
        self.position[3] == 2.0
    }

    /// Whether the light casts a shadow: it is set to, with a strength above nothing.
    pub fn casts_shadows(&self) -> bool {
        self.shadow[0] > 0.0
    }

    /// How bright the light is, as the eye weighs its colour.
    fn brightness(&self) -> f32 {
        0.2126 * self.color[0] + 0.7152 * self.color[1] + 0.0722 * self.color[2]
    }

    /// The first two lanes of `shadow`, from a light's own settings.
    fn shadow_of(cast: bool, strength: f32, bias: f32) -> [f32; 2] {
        match cast {
            true => [strength.clamp(0.0, 1.0), bias.max(0.0)],
            false => [0.0; 2],
        }
    }
}

/// A light of an entity: an entity may hold a directional, a point and a spot light.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    Sun,
    Lamp,
    Cone,
}

/// The lights buffer as a dense array. The sun, when there is a directional light, sits at index
/// 0: it is the one light the cascades and the debug shadow map darken, and the one the sky, the
/// fog and the lens flare follow.
///
/// The sun is the brightest directional light that casts a shadow, or the brightest of them all
/// when none casts one, and of two as bright the one with the lower entity id. The shadowing spot
/// is chosen by the same rule among the spots that cast.
#[derive(Default)]
pub(crate) struct Lights {
    gpu: Vec<LightGpu>,
    owners: Vec<(Entity, Kind)>,
    index: HashMap<(Entity, Kind), u32>,
    /// Indices written since the last `take_dirty`.
    dirty: Vec<u32>,
}

impl Lights {
    pub fn gpu(&self) -> &[LightGpu] {
        &self.gpu
    }

    /// Indices that changed since the last call; may include indices past the end.
    pub fn take_dirty(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.dirty)
    }

    fn set(&mut self, key: (Entity, Kind), light: Option<LightGpu>) {
        match (self.index.get(&key).copied(), light) {
            (Some(i), Some(l)) => {
                if self.gpu[i as usize] != l {
                    self.gpu[i as usize] = l;
                    self.dirty.push(i);
                }
            }
            (None, Some(l)) => {
                let i = self.gpu.len() as u32;
                self.gpu.push(l);
                self.owners.push(key);
                self.index.insert(key, i);
                self.dirty.push(i);
            }
            (Some(i), None) => {
                let last = self.gpu.len() as u32 - 1;
                self.swap(i, last);
                self.gpu.pop();
                self.owners.pop();
                self.index.remove(&key);
            }
            (None, None) => {}
        }
        // Only a directional light coming, going or changing can change which one is the sun: a
        // lamp removed from index 0 was there because the list held no directional light.
        if key.1 == Kind::Sun
            && let Some(sun) = self.chosen(LightGpu::is_directional)
        {
            self.swap(0, sun);
        }
    }

    /// The light of one kind that casts the frame's shadow of that kind: the brightest that casts
    /// one, the lower entity id of two as bright. With none casting, the brightest all the same,
    /// which then casts nothing.
    fn chosen(&self, kind: impl Fn(&LightGpu) -> bool) -> Option<u32> {
        let rank = |i: &usize| {
            let l = &self.gpu[*i];
            (l.casts_shadows(), l.brightness(), self.owners[*i].0)
        };
        (0..self.gpu.len())
            .filter(|&i| kind(&self.gpu[i]))
            .max_by(|a, b| {
                let (a, b) = (rank(a), rank(b));
                (a.0.cmp(&b.0))
                    .then(a.1.total_cmp(&b.1))
                    .then(b.2.cmp(&a.2))
            })
            .map(|i| i as u32)
    }

    /// The spot whose shadow map the frame draws, when a spot casts one.
    pub fn shadowing_spot(&self) -> Option<u32> {
        self.chosen(LightGpu::is_spot)
            .filter(|&i| self.gpu[i as usize].casts_shadows())
    }

    fn swap(&mut self, i: u32, j: u32) {
        if i == j {
            return;
        }
        self.gpu.swap(i as usize, j as usize);
        self.owners.swap(i as usize, j as usize);
        self.index.insert(self.owners[i as usize], i);
        self.index.insert(self.owners[j as usize], j);
        self.dirty.extend([i, j]);
    }
}

/// The renderer's copy of the Registry's cameras, by entity.
#[derive(Default)]
pub(crate) struct Cameras {
    pub by_entity: BTreeMap<Entity, (GlobalTransform, Camera)>,
}

impl Cameras {
    /// The main view's camera: the first active camera without a target.
    pub fn main(&self) -> Option<(Entity, GlobalTransform, Camera)> {
        self.by_entity
            .iter()
            .find(|(_, (_, c))| c.active != 0 && c.target.is_none())
            .map(|(&e, &(t, c))| (e, t, c))
    }

    /// Active cameras that render into a target entity, in entity order.
    pub fn with_targets(&self) -> impl Iterator<Item = (Entity, GlobalTransform, Camera)> + '_ {
        self.by_entity
            .iter()
            .filter(|(_, (_, c))| c.active != 0 && c.target.is_some())
            .map(|(&e, &(t, c))| (e, t, c))
    }
}

/// Cameras and lights, and the change logs they follow.
#[derive(Default)]
pub(crate) struct SceneLights {
    pub cameras: Cameras,
    pub lights: Lights,
    logs: ChangeFeed,
}

impl SceneLights {
    /// Looks at the entities whose camera, light, pose or visibility changed since the last
    /// call (every camera and light the first time, or after a log dropped entries).
    pub fn sync(&mut self, registry: &mut Registry) {
        let ids = [
            registry.register::<Camera>(),
            registry.register::<DirectionalLight>(),
            registry.register::<PointLight>(),
            registry.register::<SpotLight>(),
            registry.register::<GlobalTransform>(),
            registry.register::<RenderTransform>(),
            registry.register::<InheritedVisibility>(),
        ];
        let changed = match self.logs.poll(registry, |_| {
            ids.iter().map(|&id| ChangeLogKey::Component(id)).collect()
        }) {
            Poll::Changed(changed) => changed,
            Poll::Nothing => Vec::new(),
            Poll::Missed => {
                let mut all: Vec<Entity> = self.cameras.by_entity.keys().copied().collect();
                all.extend(self.lights.owners.iter().map(|(e, _)| *e));
                registry
                    .query::<(Entity, &Camera)>()
                    .for_each(registry, |(e, _)| all.push(e));
                registry
                    .query::<(Entity, &DirectionalLight)>()
                    .for_each(registry, |(e, _)| all.push(e));
                registry
                    .query::<(Entity, &PointLight)>()
                    .for_each(registry, |(e, _)| all.push(e));
                registry
                    .query::<(Entity, &SpotLight)>()
                    .for_each(registry, |(e, _)| all.push(e));
                all.sort_unstable();
                all.dedup();
                all
            }
        };
        for e in changed {
            self.update(registry, e);
        }
    }

    fn update(&mut self, registry: &Registry, e: Entity) {
        let camera = registry.get::<Camera>(e).copied();
        let pose = || render_pose(registry, e);
        match camera.zip(registry.get::<GlobalTransform>(e).and_then(|_| pose())) {
            Some((c, t)) => self.cameras.by_entity.insert(e, (t, c)),
            None => self.cameras.by_entity.remove(&e),
        };
        let visible = registry
            .get::<InheritedVisibility>(e)
            .is_none_or(|v| v.visible);
        let sun = registry.get::<DirectionalLight>(e).filter(|_| visible);
        // Both aimed lights travel down their entity's own -Z, so turning the entity turns the
        // light. A directional light needs no position, so one with no pose has the world's axes.
        let aim = |t: &GlobalTransform| {
            let (_, rotation, _) = t.to_scale_rotation_translation();
            (rotation * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z)
        };
        let sun = sun.map(|l| {
            let [strength, bias] =
                LightGpu::shadow_of(l.cast_shadows, l.shadow_strength, l.shadow_bias);
            LightGpu {
                position: pose()
                    .map_or(Vec3::NEG_Z, |t| aim(&t))
                    .extend(0.0)
                    .to_array(),
                color: (Vec3::from_array(l.color) * l.illuminance)
                    .extend(0.0)
                    .to_array(),
                cone: [l.shadow_distance, l.shadow_fade, l.shadow_blend, 0.0],
                shadow: [strength, bias, 0.0, 0.0],
            }
        });
        self.lights.set((e, Kind::Sun), sun);
        let lamp = registry.get::<PointLight>(e).filter(|_| visible);
        let lamp = lamp.zip(pose()).map(|(l, t)| LightGpu {
            position: Vec3::from_array(t.translation).extend(1.0).to_array(),
            color: (Vec3::from_array(l.color) * l.intensity)
                .extend(l.range.max(1e-3))
                .to_array(),
            cone: [0.0; 4],
            shadow: [0.0; 4],
        });
        self.lights.set((e, Kind::Lamp), lamp);
        // The cone's direction is the way it travels, and its two angles reach the shader as
        // cosines: the light is whole inside the inner one and falls off to the outer one.
        let cone = registry
            .get::<SpotLight>(e)
            .filter(|_| visible)
            .zip(pose())
            .map(|(l, t)| {
                let outer = l.outer_angle.clamp(1e-3, std::f32::consts::FRAC_PI_2);
                let [strength, bias] =
                    LightGpu::shadow_of(l.cast_shadows, l.shadow_strength, l.shadow_bias);
                LightGpu {
                    position: Vec3::from_array(t.translation).extend(2.0).to_array(),
                    color: (Vec3::from_array(l.color) * l.intensity)
                        .extend(l.range.max(1e-3))
                        .to_array(),
                    cone: aim(&t).extend(outer.cos()).to_array(),
                    shadow: [strength, bias, l.inner_angle.clamp(0.0, outer).cos(), 0.0],
                }
            });
        self.lights.set((e, Kind::Cone), cone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(directional: bool, x: f32) -> Option<LightGpu> {
        Some(LightGpu {
            position: [x, 0.0, 0.0, if directional { 0.0 } else { 1.0 }],
            color: [1.0; 4],
            cone: [0.0; 4],
            shadow: [1.0, 0.0, 0.0, 0.0],
        })
    }

    /// A directional light marked `x`, as bright as `brightness`, casting a shadow or not.
    fn sun(x: f32, brightness: f32, casts: bool) -> Option<LightGpu> {
        Some(LightGpu {
            color: [brightness; 4],
            shadow: [if casts { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
            ..light(true, x).unwrap()
        })
    }

    fn e(i: u64) -> Entity {
        Entity::from_bits((1 << 32) | i).unwrap()
    }

    #[test]
    fn a_directional_light_stays_first_while_lights_come_and_go() {
        let mut l = Lights::default();
        l.set((e(1), Kind::Lamp), light(false, 1.0));
        l.set((e(2), Kind::Lamp), light(false, 2.0));
        l.set((e(3), Kind::Sun), light(true, 3.0));
        assert!(l.gpu()[0].is_directional());
        l.set((e(4), Kind::Sun), light(true, 4.0));
        assert_eq!(l.gpu()[0].position[0], 3.0, "the first sun keeps its place");
        l.take_dirty();
        // Removing the first sun puts the other one first.
        l.set((e(3), Kind::Sun), None);
        assert_eq!(l.gpu().len(), 3);
        assert_eq!(l.gpu()[0].position[0], 4.0);
        // Removing a lamp moves the last light into its place.
        l.set((e(1), Kind::Lamp), None);
        let xs: Vec<f32> = l.gpu().iter().map(|g| g.position[0]).collect();
        assert_eq!(xs.len(), 2);
        assert!(xs.contains(&2.0) && xs.contains(&4.0));
        for (i, &(owner, kind)) in l.owners.iter().enumerate() {
            assert_eq!(l.index[&(owner, kind)], i as u32);
        }
        // An unchanged light is not dirty.
        l.take_dirty();
        l.set((e(2), Kind::Lamp), light(false, 2.0));
        assert!(l.take_dirty().is_empty());
    }

    #[test]
    fn the_sun_is_the_brightest_directional_light_that_casts_a_shadow() {
        let first = |l: &Lights| l.gpu()[0].position[0];
        // Whatever order they arrive in, and whichever was there first.
        for order in [[1, 2, 3], [3, 2, 1], [2, 3, 1]] {
            let mut l = Lights::default();
            l.set((e(9), Kind::Lamp), light(false, 9.0));
            for i in order {
                let (brightness, casts) = [(5.0, false), (2.0, true), (1.0, true)][i - 1];
                l.set((e(i as u64), Kind::Sun), sun(i as f32, brightness, casts));
            }
            assert_eq!(first(&l), 2.0, "{order:?}: the brightest that casts");
            // One that stops casting gives its place to the next.
            l.set((e(2), Kind::Sun), sun(2.0, 2.0, false));
            assert_eq!(first(&l), 3.0, "{order:?}: the only one left casting");
            // With none casting, the brightest of them all is still the sun the sky follows.
            l.set((e(3), Kind::Sun), sun(3.0, 1.0, false));
            assert_eq!(first(&l), 1.0, "{order:?}: none casts");
            // A light made brighter than the sun takes its place.
            l.set((e(3), Kind::Sun), sun(3.0, 8.0, false));
            assert_eq!(first(&l), 3.0, "{order:?}: the brightest");
            for (i, &(owner, kind)) in l.owners.iter().enumerate() {
                assert_eq!(l.index[&(owner, kind)], i as u32);
            }
        }
    }

    #[test]
    fn of_two_suns_as_bright_the_lower_entity_id_is_the_sun() {
        for order in [[4u64, 7], [7, 4]] {
            let mut l = Lights::default();
            for i in order {
                l.set((e(i), Kind::Sun), sun(i as f32, 3.0, true));
            }
            assert_eq!(l.gpu()[0].position[0], 4.0, "{order:?}");
        }
    }

    #[test]
    fn the_shadowing_spot_is_the_brightest_spot_that_casts_a_shadow() {
        let spot = |x: f32, brightness: f32, casts: bool| {
            Some(LightGpu {
                position: [x, 0.0, 0.0, 2.0],
                ..sun(x, brightness, casts).unwrap()
            })
        };
        let mut l = Lights::default();
        assert_eq!(l.shadowing_spot(), None);
        l.set((e(1), Kind::Cone), spot(1.0, 9.0, false));
        assert_eq!(l.shadowing_spot(), None, "the only spot casts none");
        l.set((e(2), Kind::Cone), spot(2.0, 1.0, true));
        l.set((e(3), Kind::Cone), spot(3.0, 4.0, true));
        l.set((e(4), Kind::Cone), spot(4.0, 4.0, true));
        let chosen = l.shadowing_spot().unwrap();
        assert_eq!(l.gpu()[chosen as usize].position[0], 3.0);
        // A sun at index 0 is never taken for it.
        l.set((e(5), Kind::Sun), sun(5.0, 50.0, true));
        let chosen = l.shadowing_spot().unwrap();
        assert_eq!(l.gpu()[chosen as usize].position[0], 3.0);
    }
}

#[cfg(test)]
mod probe_tests {
    use super::*;

    fn probe(at: [f32; 3], radius: f32, colour: [f32; 3], blend: f32) -> ProbeGpu {
        ProbeGpu {
            centre: [at[0], at[1], at[2], radius],
            color: [colour[0], colour[1], colour[2], blend],
        }
    }

    /// What a reflection shows: the probe's colour where it is, faded towards the sky as the
    /// coverage falls, so the result is continuous across the probe's own radius.
    fn reflected(probes: &[ProbeGpu], point: Vec3, sky: [f32; 3]) -> [f32; 3] {
        match probe_environment(probes, point) {
            None => sky,
            Some((c, w)) => [
                c[0] * w + sky[0] * (1.0 - w),
                c[1] * w + sky[1] * (1.0 - w),
                c[2] * w + sky[2] * (1.0 - w),
            ],
        }
    }

    #[test]
    fn a_point_outside_every_probe_has_only_the_sky() {
        let probes = [probe([0.0, 0.0, 0.0], 1.0, [1.0, 0.0, 0.0], 1.0)];
        assert_eq!(probe_environment(&probes, Vec3::new(2.0, 0.0, 0.0)), None);
        assert_eq!(probe_environment(&[], Vec3::ZERO), None);
    }

    #[test]
    fn a_point_at_a_probes_centre_takes_its_colour_whole() {
        let probes = [probe([0.0, 0.0, 0.0], 1.0, [0.2, 0.4, 0.6], 0.5)];
        let (colour, coverage) = probe_environment(&probes, Vec3::ZERO).unwrap();
        assert!((colour[2] - 0.6).abs() < 1e-5, "{colour:?}");
        assert!((coverage - 1.0).abs() < 1e-5, "{coverage}");
    }

    #[test]
    fn two_probes_meeting_blend_across_the_boundary_between_them() {
        // Red and blue a radius apart, so their spheres overlap and the midpoint is inside both.
        let probes = [
            probe([-0.5, 0.0, 0.0], 1.0, [1.0, 0.0, 0.0], 1.0),
            probe([0.5, 0.0, 0.0], 1.0, [0.0, 0.0, 1.0], 1.0),
        ];
        let (middle, _) = probe_environment(&probes, Vec3::ZERO).unwrap();
        assert!(
            middle[0] > 0.4 && middle[2] > 0.4,
            "{middle:?} is not a mix"
        );
        let (near_red, _) = probe_environment(&probes, Vec3::new(-0.9, 0.0, 0.0)).unwrap();
        assert!(near_red[0] > 0.9 && near_red[2] < 0.1, "{near_red:?}");
    }

    #[test]
    fn a_probe_fades_into_the_sky_at_its_radius_without_a_step() {
        // Walking out through the radius, the reflection goes from the probe's colour to the sky's
        // in small increments. Without the blend band the coverage drops from one to zero between
        // two samples, and the sphere has a hard edge against the sky. The walk has to cross the
        // radius: an earlier version stopped at 0.9 of it and passed with no blend band at all.
        let probes = [probe([0.0, 0.0, 0.0], 1.0, [1.0, 1.0, 1.0], 1.0)];
        let sky = [0.0, 0.0, 0.0];
        let mut last = reflected(&probes, Vec3::ZERO, sky)[0];
        let mut biggest = 0.0f32;
        for i in 0..=400u16 {
            let d = 1.05 * f32::from(i) / 400.0;
            let now = reflected(&probes, Vec3::new(d, 0.0, 0.0), sky)[0];
            biggest = biggest.max((now - last).abs());
            last = now;
        }
        assert!(
            biggest < 0.05,
            "the reflection steps by {biggest} at the radius"
        );
    }
}
