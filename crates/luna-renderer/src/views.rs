//! Cameras and lights as the renderer keeps them, followed from the Registry's change logs: only
//! entities whose camera, light, pose or visibility changed are looked at, and only changed
//! lights are written to the GPU.

use std::collections::{BTreeMap, HashMap};

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use luna_ecs::{ChangeFeed, ChangeLogKey, Entity, Poll, Registry};
use luna_scene::{GlobalTransform, InheritedVisibility, RenderTransform, render_pose};

use crate::shaders::{ATLAS_COLUMNS, POINT_FACE_TILES};
use crate::{Camera, DirectionalLight, PointLight, Probe, SpotLight};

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
    /// lane left beside the outer one, and w one more than the shadow atlas tile the light holds,
    /// 0 for none.
    pub shadow: [f32; 4],
}

/// A probe as the passes that light surfaces read it.
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct ProbeGpu {
    /// xyz the centre its faces are captured from, w the share of the volume that blends into a
    /// neighbour.
    pub centre: [f32; 4],
    /// xyz the half extents (a sphere's radius in all three), w what its light is multiplied by.
    pub extent: [f32; 4],
    /// How the volume is turned, a quaternion.
    pub rotation: [f32; 4],
    /// rgb what it shows before its capture lands, a how much of that covers the sky.
    pub color: [f32; 4],
    /// x the first of its six layers in the probe array, `NO_LAYER` while it holds no capture;
    /// y its shape.
    pub faces: [u32; 4],
}

/// A probe's layer when it holds no capture.
pub(crate) const NO_LAYER: u32 = u32::MAX;

/// How many probes reach a pixel at most: the passes take the first that many in the list and
/// leave the rest.
pub(crate) const PROBES_PER_PIXEL: usize = 4;

impl ProbeGpu {
    /// The volume a probe's pose places; `layer` is the first of its faces in the probe array, or
    /// `NO_LAYER`.
    pub fn of(pose: &GlobalTransform, probe: &Probe, layer: u32) -> Self {
        let (scale, rotation, translation) = pose.to_scale_rotation_translation();
        let scale = scale.abs().max(Vec3::splat(1e-4));
        let (extent, rotation) = match probe.shape {
            Probe::BOX => (scale, rotation),
            _ => (Vec3::splat(scale.max_element()), glam::Quat::IDENTITY),
        };
        ProbeGpu {
            centre: translation.extend(probe.blend.clamp(0.0, 1.0)).to_array(),
            extent: extent.extend(probe.intensity.max(0.0)).to_array(),
            rotation: rotation.to_array(),
            color: probe.color,
            faces: [layer, probe.shape.min(Probe::BOX), 0, 0],
        }
    }

    /// The radius of a sphere around the whole volume.
    fn reach(&self) -> f32 {
        Vec3::from_slice(&self.extent[..3]).length()
    }

    /// The share of the volume a probe takes up, for putting small probes first.
    pub fn size(&self) -> f32 {
        self.extent[0] * self.extent[1] * self.extent[2]
    }

    /// How much the probe weighs at `point`: full at its centre, nothing at its edge, and `blend`
    /// narrows the outer part where it falls. The shaders' `probe_weight` is the same rule.
    #[cfg(test)]
    pub fn weight(&self, point: Vec3) -> f32 {
        let centre = Vec3::from_slice(&self.centre[..3]);
        let rotation = glam::Quat::from_array(self.rotation);
        let local = rotation.inverse() * (point - centre) / Vec3::from_slice(&self.extent[..3]);
        let d = match self.faces[1] {
            Probe::BOX => local.abs().max_element(),
            _ => local.length(),
        };
        if d >= 1.0 {
            return 0.0;
        }
        let edge = ((1.0 - d) / self.centre[3].max(1e-4)).clamp(0.0, 1.0);
        edge * edge
    }
}

/// How many probes in `probes` may be left out somewhere: those whose volume at least
/// `PROBES_PER_PIXEL` probes before them in the list reach into, so a pixel there may find them
/// past its bound. Counted by the spheres around the volumes, so it errs towards too many.
pub(crate) fn crowded(probes: &[ProbeGpu]) -> u32 {
    let centre = |p: &ProbeGpu| Vec3::from_slice(&p.centre[..3]);
    let mut count = 0;
    for (i, p) in probes.iter().enumerate() {
        let reaching = (probes[..i].iter())
            .filter(|q| centre(q).distance(centre(p)) < q.reach() + p.reach())
            .count();
        count += u32::from(reaching >= PROBES_PER_PIXEL);
    }
    count
}

/// The environment a point sees from the probes around it, as the shaders' `probes_around` mixes
/// it for probes that hold no capture: their colours averaged by weight, and how much of that
/// there is against the sky it fades into. `None` outside every probe, where a surface has only
/// the sky. At most `PROBES_PER_PIXEL` probes count, the first in the list.
///
/// This is the reference the shader's rule mirrors: the properties below are stated against code
/// that can be tested, and the GPU tests hold the shader to the same ones.
#[cfg(test)]
pub(crate) fn probe_environment(probes: &[ProbeGpu], point: Vec3) -> Option<([f32; 3], f32)> {
    let mut sum = Vec3::ZERO;
    let mut total = 0.0f32;
    let mut coverage = 0.0f32;
    let reaching = probes.iter().map(|p| (p, p.weight(point)));
    for (p, weight) in reaching.filter(|(_, w)| *w > 0.0).take(PROBES_PER_PIXEL) {
        let weight = weight * p.color[3];
        sum += Vec3::from_slice(&p.color[..3]) * p.extent[3] * weight;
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
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) enum Kind {
    Sun,
    Lamp,
    Cone,
}

/// The lights buffer as a dense array. The sun, when there is a directional light, sits at index
/// 0: it is the one light the cascades and the debug shadow map darken, and the one the sky, the
/// fog and the lens flare follow.
///
/// The sun is the brightest directional light, whatever its shadow settings, and of two as bright
/// the one with the lower entity id; its cascades are drawn only while it casts, and no other
/// directional light casts in its place. Spots that cast hold tiles of the shadow atlas.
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
            (Some(i), Some(mut l)) => {
                // The tile the light holds is the renderer's to give, not the Registry's.
                l.shadow[3] = self.gpu[i as usize].shadow[3];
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

    /// The brightest of the lights `which` takes, the lower entity id of two as bright. Of the
    /// directional lights it is the sun, whatever its shadow settings.
    fn chosen(&self, which: impl Fn(&LightGpu) -> bool) -> Option<u32> {
        let rank = |i: &usize| (self.gpu[*i].brightness(), self.owners[*i].0);
        (0..self.gpu.len())
            .filter(|&i| which(&self.gpu[i]))
            .max_by(|a, b| {
                let (a, b) = (rank(a), rank(b));
                a.0.total_cmp(&b.0).then(b.1.cmp(&a.1))
            })
            .map(|i| i as u32)
    }

    /// Gives the shadow atlas's tiles to the point and spot lights that cast, and writes each
    /// record's tile lane. `held` is which light holds each tile, kept between frames; `size` how
    /// large a light's reach looks from the nearest view, `None` when no view sees it. The casters
    /// a view sees are ranked by that size, the lower entity id of two as large, so neither the
    /// order of the list nor a light that leaves it decides who casts. A spot takes one tile and a
    /// point six, a block of `POINT_FACE_TILES`; down the ranking each caster is in while `held`
    /// has that many tiles left, a point that then finds no free block is left out, and those
    /// below it go on taking theirs. One that held tiles keeps the same ones, so the depth cached
    /// in them stays good. Returns how many casters a view sees were left without tiles.
    pub fn assign_tiles(
        &mut self,
        held: &mut [Option<(Entity, Kind)>],
        size: impl Fn(&LightGpu) -> Option<f32>,
    ) -> u32 {
        let mut ranked: Vec<(f32, (Entity, Kind), usize)> = (0..self.gpu.len())
            .filter(|&i| !self.gpu[i].is_directional() && self.gpu[i].casts_shadows())
            .filter_map(|i| Some((size(&self.gpu[i])?, self.owners[i], i)))
            .collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let point = |i: usize| !self.gpu[i].is_spot();
        // Points that found no free block: the ranking is walked again without them.
        let mut blocked = vec![];
        let (chosen, next) = 'walk: loop {
            let mut room = held.len();
            let mut chosen = vec![];
            for r in ranked.iter().filter(|r| !blocked.contains(&r.1)) {
                let need = if point(r.2) {
                    POINT_FACE_TILES.len()
                } else {
                    1
                };
                if need <= room {
                    room -= need;
                    chosen.push(*r);
                }
            }
            let mut next = held.to_vec();
            for holder in next.iter_mut() {
                if holder.is_some_and(|h| chosen.iter().all(|r| r.1 != h)) {
                    *holder = None;
                }
            }
            for r in &chosen {
                if !next.contains(&Some(r.1)) && !take_tiles(&mut next, r.1, point(r.2)) {
                    blocked.push(r.1);
                    continue 'walk;
                }
            }
            break (chosen, next);
        };
        held.copy_from_slice(&next);
        let mut lanes = vec![0.0; self.gpu.len()];
        for &(_, light, i) in &chosen {
            // A point's block is named by its first tile, the lowest.
            let first = held.iter().position(|h| *h == Some(light)).unwrap();
            lanes[i] = first as f32 + 1.0;
        }
        for (i, lane) in lanes.into_iter().enumerate() {
            if self.gpu[i].shadow[3] != lane {
                self.gpu[i].shadow[3] = lane;
                self.dirty.push(i as u32);
            }
        }
        (ranked.len() - chosen.len()) as u32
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

/// Puts `light` into free tiles of `held`, false when it finds none: a point light into a block of
/// `POINT_FACE_TILES`, the one furthest right that is free, and a spot into one tile, from the
/// atlas's first column and then its last before the ones between, so the spots leave a point's
/// block room. shortcut: holders never move, so spots left in both outer columns keep a point out
/// while six tiles are free; move a spot's tile when scenes show it.
fn take_tiles(held: &mut [Option<(Entity, Kind)>], light: (Entity, Kind), point: bool) -> bool {
    let columns = ATLAS_COLUMNS as usize;
    let free = |held: &[Option<(Entity, Kind)>], t: usize| held.get(t).is_some_and(Option::is_none);
    let tiles: Vec<usize> = match point {
        true => match (0..=columns - 3)
            .rev()
            .find(|&first| POINT_FACE_TILES.iter().all(|o| free(held, first + o)))
        {
            Some(first) => POINT_FACE_TILES.iter().map(|o| first + o).collect(),
            None => return false,
        },
        false => {
            let mut order: Vec<usize> = (0..held.len()).collect();
            order.sort_by_key(|t| match t % columns {
                0 => 0,
                c if c == columns - 1 => 1,
                c => 1 + c,
            });
            match order.into_iter().find(|&t| free(held, t)) {
                Some(t) => vec![t],
                None => return false,
            }
        }
    };
    for t in tiles {
        held[t] = Some(light);
    }
    true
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
        let lamp = lamp.zip(pose()).map(|(l, t)| {
            let [strength, bias] =
                LightGpu::shadow_of(l.cast_shadows, l.shadow_strength, l.shadow_bias);
            LightGpu {
                position: Vec3::from_array(t.translation).extend(1.0).to_array(),
                color: (Vec3::from_array(l.color) * l.intensity)
                    .extend(l.range.max(1e-3))
                    .to_array(),
                cone: [0.0; 4],
                shadow: [strength, bias, 0.0, 0.0],
            }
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
    fn the_sun_is_the_brightest_directional_light_whether_or_not_it_casts_a_shadow() {
        let first = |l: &Lights| l.gpu()[0].position[0];
        // Whatever order they arrive in, and whichever was there first.
        for order in [[1, 2, 3], [3, 2, 1], [2, 3, 1]] {
            let mut l = Lights::default();
            l.set((e(9), Kind::Lamp), light(false, 9.0));
            for i in order {
                let (brightness, casts) = [(5.0, false), (2.0, true), (1.0, true)][i - 1];
                l.set((e(i as u64), Kind::Sun), sun(i as f32, brightness, casts));
            }
            assert_eq!(first(&l), 1.0, "{order:?}: the brightest, which casts none");
            // A sun made dimmer than another gives its place to the brighter.
            l.set((e(1), Kind::Sun), sun(1.0, 0.5, false));
            assert_eq!(first(&l), 2.0, "{order:?}: the brightest left");
            // The sun that stops casting is the sun all the same.
            l.set((e(2), Kind::Sun), sun(2.0, 2.0, false));
            assert_eq!(first(&l), 2.0, "{order:?}: casting chooses nothing");
            // A light made brighter than the sun takes its place.
            l.set((e(3), Kind::Sun), sun(3.0, 8.0, true));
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

    /// A spot marked `x` whose reach looks `x` large from the nearest view, casting or not.
    fn spot(x: f32, casts: bool) -> Option<LightGpu> {
        Some(LightGpu {
            position: [x, 0.0, 0.0, 2.0],
            ..sun(x, 1.0, casts).unwrap()
        })
    }

    /// How large a spot's reach looks in these tests: its mark, and unseen when the mark is
    /// negative.
    fn size(l: &LightGpu) -> Option<f32> {
        (l.position[0] >= 0.0).then_some(l.position[0])
    }

    /// A point light marked `x` whose reach looks `x` large from the nearest view, casting or not.
    fn lamp(x: f32, casts: bool) -> Option<LightGpu> {
        Some(LightGpu {
            position: [x, 0.0, 0.0, 1.0],
            ..sun(x, 1.0, casts).unwrap()
        })
    }

    /// The tile the spot of entity `owner` holds, as its record says.
    fn tile(l: &Lights, owner: u64) -> Option<usize> {
        lane(l, owner, Kind::Cone)
    }

    /// The first tile the light of entity `owner` holds, as its record says.
    fn lane(l: &Lights, owner: u64, kind: Kind) -> Option<usize> {
        let lane = l.gpu()[l.index[&(e(owner), kind)] as usize].shadow[3];
        (lane > 0.0).then(|| lane as usize - 1)
    }

    /// The tiles the point light of entity `owner` holds, which its record names by the first.
    fn block(l: &Lights, held: &[Option<(Entity, Kind)>], owner: u64) -> Vec<usize> {
        let tiles: Vec<usize> = (0..held.len())
            .filter(|&t| held[t] == Some((e(owner), Kind::Lamp)))
            .collect();
        if let Some(&first) = tiles.first() {
            assert_eq!(lane(l, owner, Kind::Lamp), Some(first));
        }
        tiles
    }

    #[test]
    fn the_casters_whose_reach_looks_largest_hold_the_tiles_whatever_order_they_arrive_in() {
        let mut found = vec![];
        for order in [
            [1u64, 2, 3, 4, 5, 6, 7],
            [7, 6, 5, 4, 3, 2, 1],
            [4, 1, 7, 2, 6, 3, 5],
        ] {
            let mut l = Lights::default();
            l.set((e(9), Kind::Lamp), lamp(9.0, false));
            for i in order {
                // 1 casts none and 2 is in no view; 3 and 4 look as large, 5, 6 and 7 larger.
                let light = match i {
                    1 => spot(50.0, false),
                    2 => spot(-1.0, true),
                    3 | 4 => spot(2.0, true),
                    _ => spot(i as f32, true),
                };
                l.set((e(i), Kind::Cone), light);
            }
            let mut held = [None; 4];
            let left_out = l.assign_tiles(&mut held, size);
            assert_eq!(
                left_out, 1,
                "{order:?}: five casters compete for four tiles"
            );
            let tiles: Vec<_> = (1..=7).map(|i| tile(&l, i)).collect();
            // Of the two as large, the lower entity id.
            assert!(
                tiles[2].is_some() && tiles[3].is_none(),
                "{order:?}: {tiles:?}"
            );
            assert!(
                tiles[0].is_none() && tiles[1].is_none(),
                "{order:?}: {tiles:?}"
            );
            assert!(
                tiles[4..].iter().all(Option::is_some),
                "{order:?}: {tiles:?}"
            );
            let lamp = l.index[&(e(9), Kind::Lamp)] as usize;
            assert_eq!(
                l.gpu()[lamp].shadow[3],
                0.0,
                "{order:?}: a lamp holds no tile"
            );
            for (t, holder) in held.iter().enumerate() {
                let i = holder.unwrap().0.to_bits() & 0xffff_ffff;
                assert_eq!(tile(&l, i), Some(t), "{order:?}");
            }
            found.push(tiles);
        }
        assert!(found.windows(2).all(|w| w[0] == w[1]), "{found:?}");
    }

    #[test]
    fn a_caster_keeps_its_tile_while_other_lights_come_and_go() {
        let mut l = Lights::default();
        l.set((e(8), Kind::Lamp), lamp(8.0, false));
        for i in 1..=5u64 {
            l.set((e(i), Kind::Cone), spot(i as f32, true));
        }
        let mut held = [None; 3];
        assert_eq!(l.assign_tiles(&mut held, size), 2);
        let before: Vec<_> = (1..=5).map(|i| tile(&l, i)).collect();
        assert_eq!(&before[..2], [None, None]);
        // An unrelated light leaves, moving the last record into its place: nothing changes hands,
        // and a second assignment writes no record.
        l.set((e(8), Kind::Lamp), None);
        l.take_dirty();
        assert_eq!(l.assign_tiles(&mut held, size), 2);
        assert_eq!((1..=5).map(|i| tile(&l, i)).collect::<Vec<_>>(), before);
        assert!(l.take_dirty().is_empty());
        // A larger caster comes: the smallest holder gives its tile up, and the newcomer takes
        // that tile while the others keep theirs.
        l.set((e(6), Kind::Cone), spot(6.0, true));
        assert_eq!(l.assign_tiles(&mut held, size), 3);
        assert_eq!(tile(&l, 3), None);
        assert_eq!(tile(&l, 6), before[2]);
        assert_eq!((tile(&l, 4), tile(&l, 5)), (before[3], before[4]));
        // A holder stops casting: the largest left out takes its tile.
        l.set((e(5), Kind::Cone), spot(5.0, false));
        assert_eq!(l.assign_tiles(&mut held, size), 2);
        assert_eq!(tile(&l, 5), None);
        assert_eq!(tile(&l, 3), before[4]);
        // Moving a light's record keeps the tile it holds.
        l.set((e(4), Kind::Cone), spot(4.5, true));
        assert_eq!(tile(&l, 4), before[3]);
    }

    #[test]
    fn a_point_light_keeps_its_block_of_six_tiles_while_spots_come_and_go() {
        let mut l = Lights::default();
        let mut held = [None; 8];
        l.set((e(1), Kind::Lamp), lamp(5.0, true));
        l.set((e(2), Kind::Cone), spot(3.0, true));
        assert_eq!(l.assign_tiles(&mut held, size), 0);
        let first = block(&l, &held, 1)[0];
        // Three tiles across and two down.
        let tiles = [0, 1, 2, 4, 5, 6].map(|t| first + t);
        assert_eq!(block(&l, &held, 1), tiles);
        // One point and two spots fill the atlas; a third spot that ranks below them is left out.
        l.set((e(3), Kind::Cone), spot(2.0, true));
        l.set((e(4), Kind::Cone), spot(1.0, true));
        assert_eq!(l.assign_tiles(&mut held, size), 1);
        let spots = (tile(&l, 2), tile(&l, 3));
        assert!(spots.0.is_some() && spots.1.is_some(), "{held:?}");
        assert_eq!(tile(&l, 4), None);
        assert_eq!(block(&l, &held, 1), tiles);
        // A spot that ranks above the point takes the lowest spot's tile; the point keeps its
        // block.
        l.set((e(5), Kind::Cone), spot(6.0, true));
        assert_eq!(l.assign_tiles(&mut held, size), 2);
        assert_eq!(tile(&l, 5), spots.1);
        assert_eq!((tile(&l, 2), tile(&l, 3)), (spots.0, None));
        assert_eq!(block(&l, &held, 1), tiles);
        // A holder stops casting: the largest spot left out takes its tile.
        l.set((e(2), Kind::Cone), spot(3.0, false));
        assert_eq!(l.assign_tiles(&mut held, size), 1);
        assert_eq!(tile(&l, 3), spots.0);
        assert_eq!(block(&l, &held, 1), tiles);
        // Nothing changed: no record is written.
        l.take_dirty();
        assert_eq!(l.assign_tiles(&mut held, size), 1);
        assert!(l.take_dirty().is_empty());
    }

    #[test]
    fn a_point_light_that_finds_no_block_is_left_out_and_the_spots_below_it_take_tiles() {
        let mut l = Lights::default();
        let mut held = [None; 8];
        // Two points rank above three spots: the first takes a block, the second finds six tiles
        // too many for what is left, and the spots below it take the two that are.
        l.set((e(1), Kind::Lamp), lamp(9.0, true));
        l.set((e(2), Kind::Lamp), lamp(8.0, true));
        for i in 3..=5u64 {
            l.set((e(i), Kind::Cone), spot(i as f32 - 2.0, true));
        }
        assert_eq!(l.assign_tiles(&mut held, size), 2);
        assert_eq!(block(&l, &held, 1).len(), 6);
        assert!(block(&l, &held, 2).is_empty());
        assert_eq!(lane(&l, 2, Kind::Lamp), None);
        assert!(tile(&l, 4).is_some() && tile(&l, 5).is_some());
        assert_eq!(tile(&l, 3), None);
        // The points go, and spots hold tiles in both outer columns of the atlas: six tiles are
        // free, but no three across and two down.
        l.set((e(1), Kind::Lamp), None);
        l.set((e(2), Kind::Lamp), None);
        for i in 6..=7u64 {
            l.set((e(i), Kind::Cone), spot(i as f32 - 2.0, true));
        }
        assert_eq!(l.assign_tiles(&mut held, size), 0);
        for i in [3, 4, 6] {
            l.set((e(i), Kind::Cone), None);
        }
        assert_eq!(l.assign_tiles(&mut held, size), 0);
        let columns: Vec<usize> = [5, 7].map(|i| tile(&l, i).unwrap() % 4).into();
        assert!(columns.contains(&0) && columns.contains(&3), "{held:?}");
        // A point that ranks above them all finds no block: it is left out, counted, and a spot
        // that ranks below it still takes a tile; the holders keep theirs.
        let before = [5, 7].map(|i| tile(&l, i));
        l.set((e(8), Kind::Lamp), lamp(9.0, true));
        l.set((e(9), Kind::Cone), spot(0.5, true));
        assert_eq!(l.assign_tiles(&mut held, size), 1);
        assert!(block(&l, &held, 8).is_empty());
        assert!(tile(&l, 9).is_some());
        assert_eq!([5, 7].map(|i| tile(&l, i)), before);
    }
}

#[cfg(test)]
mod probe_tests {
    use super::*;

    fn probe(at: [f32; 3], radius: f32, colour: [f32; 3], blend: f32) -> ProbeGpu {
        let pose = GlobalTransform::from_affine(glam::Affine3A::from_scale_rotation_translation(
            Vec3::splat(radius),
            glam::Quat::IDENTITY,
            Vec3::from(at),
        ));
        let probe = Probe {
            color: [colour[0], colour[1], colour[2], 1.0],
            blend,
            ..Probe::default()
        };
        ProbeGpu::of(&pose, &probe, NO_LAYER)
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
    fn a_stand_in_covers_the_sky_by_its_alpha_and_shows_by_its_intensity() {
        let pose = GlobalTransform::default();
        let half = Probe {
            color: [1.0, 0.0, 0.0, 0.5],
            intensity: 2.0,
            blend: 0.0,
            ..Probe::default()
        };
        let (colour, coverage) =
            probe_environment(&[ProbeGpu::of(&pose, &half, NO_LAYER)], Vec3::ZERO).unwrap();
        assert!((colour[0] - 2.0).abs() < 1e-5, "{colour:?}");
        assert!((coverage - 0.5).abs() < 1e-5, "{coverage}");
        let none = Probe {
            color: [1.0, 0.0, 0.0, 0.0],
            ..half
        };
        let probes = [ProbeGpu::of(&pose, &none, NO_LAYER)];
        assert_eq!(probe_environment(&probes, Vec3::ZERO), None);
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

    #[test]
    fn a_box_probe_reaches_its_corners_and_turns_with_its_entity() {
        // A box 4 x 1 x 1 turned a quarter around Y: it runs along Z, so a point 1.5 down Z is
        // inside and the same point down X is not. A sphere of the box's largest half extent
        // would hold both.
        let turn = glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let pose = GlobalTransform::from_affine(glam::Affine3A::from_scale_rotation_translation(
            Vec3::new(2.0, 0.5, 0.5),
            turn,
            Vec3::ZERO,
        ));
        let probe = Probe {
            shape: Probe::BOX,
            blend: 0.0,
            ..Probe::default()
        };
        let p = ProbeGpu::of(&pose, &probe, NO_LAYER);
        assert_eq!(p.weight(Vec3::new(0.0, 0.0, 1.5)), 1.0);
        assert_eq!(p.weight(Vec3::new(1.5, 0.0, 0.0)), 0.0);
        // A corner of the box is inside it, which a sphere through its faces would leave out.
        assert_eq!(p.weight(Vec3::new(0.45, 0.45, 1.9)), 1.0);
    }

    #[test]
    fn a_pixel_takes_at_most_four_probes_and_the_ones_past_them_are_counted() {
        // Five probes over one point, the fifth blue among four red ones: it is left out there, and
        // counted as crowded; four alone crowd nothing.
        let mut probes: Vec<ProbeGpu> = (0..4)
            .map(|i| probe([i as f32 * 0.1, 0.0, 0.0], 1.0, [1.0, 0.0, 0.0], 1.0))
            .collect();
        assert_eq!(crowded(&probes), 0);
        probes.push(probe([0.0, 0.0, 0.0], 1.0, [0.0, 0.0, 1.0], 1.0));
        let (colour, _) = probe_environment(&probes, Vec3::ZERO).unwrap();
        assert_eq!(colour[2], 0.0, "{colour:?}");
        assert_eq!(crowded(&probes), 1);
        // Far from the others it is alone, and nothing is crowded.
        probes[4] = probe([10.0, 0.0, 0.0], 1.0, [0.0, 0.0, 1.0], 1.0);
        assert_eq!(crowded(&probes), 0);
    }
}
