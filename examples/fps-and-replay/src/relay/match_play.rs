use std::collections::VecDeque;

use glam::{Quat, Vec2, Vec3, Vec3A};
use luna::luna_scene::Transform;
use luna::{Entity, Registry};
use luna_physics_module::character::CharacterInput;
use luna_physics_module::{Physics, QueryFilter, Velocity, physics_of};

use super::{Input, RelayRules, RelayStatus, Scene};

pub const OPPONENTS: usize = 12;
pub const BOSS: usize = OPPONENTS + 1;
pub const ROSTER: usize = BOSS + 1;
pub const HZ: usize = 60;
const HISTORY: usize = HZ * 6;
const AFTERMATH: usize = HZ;
const MAGAZINE: u32 = RelayStatus::MAGAZINE;
pub const RELOAD: u32 = 66;
const RANGE: f32 = 55.0;
pub const BOSS_HEALTH: u32 = 320;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Operator,
    Sentinel,
    Skimmer,
    Lancer,
    Warden,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Operator,
        Self::Sentinel,
        Self::Skimmer,
        Self::Lancer,
        Self::Warden,
    ];

    pub fn of(index: usize) -> Self {
        match index {
            0 => Self::Operator,
            1..=4 => Self::Sentinel,
            5..=8 => Self::Skimmer,
            9..=12 => Self::Lancer,
            _ => Self::Warden,
        }
    }

    pub fn model(self) -> &'static str {
        match self {
            Self::Operator => "Operator",
            Self::Sentinel => "Sentinel",
            Self::Skimmer => "Skimmer",
            Self::Lancer => "Lancer",
            Self::Warden => "Warden",
        }
    }

    pub fn callsign(index: usize) -> String {
        let kind = Self::of(index);
        if index == 0 || index == BOSS {
            return kind.model().into();
        }
        format!("{} {:02}", kind.model(), (index - 1) % 4 + 1)
    }

    pub fn view_model(self) -> &'static str {
        match self {
            Self::Operator => "Emitter",
            Self::Sentinel => "SentinelEmitter",
            Self::Skimmer => "SkimmerEmitter",
            Self::Lancer => "LancerEmitter",
            Self::Warden => "BossEmitter",
        }
    }

    pub fn max_health(self) -> u32 {
        match self {
            Self::Operator => 300,
            Self::Sentinel => 66,
            Self::Skimmer => 44,
            Self::Lancer => 55,
            Self::Warden => BOSS_HEALTH,
        }
    }

    pub fn color(self) -> [f32; 3] {
        match self {
            Self::Operator => [0.18, 1.0, 0.8],
            Self::Sentinel => [1.0, 0.58, 0.16],
            Self::Skimmer => [0.3, 1.0, 0.34],
            Self::Lancer => [0.65, 0.38, 1.0],
            Self::Warden => [1.0, 0.21, 0.12],
        }
    }

    fn eye_height(self) -> f32 {
        if self == Self::Warden { 0.83 } else { 0.48 }
    }
}

#[derive(Clone, Copy)]
pub struct Pilot {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub health: u32,
    pub cooldown: u32,
    pub charge: u32,
    pub recoil: u32,
    pub damage: u32,
    pub hit: u32,
    pub leg: usize,
}

impl Pilot {
    pub fn look(self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)
    }

    pub fn eye(self, index: usize) -> Vec3 {
        self.position + Vec3::Y * Kind::of(index).eye_height()
    }

    fn aim(&mut self, target: Vec3, index: usize, tracking: f32) {
        let delta = target - self.eye(index);
        let yaw = (-delta.x).atan2(-delta.z);
        self.yaw += angle_delta(self.yaw, yaw).clamp(-tracking, tracking);
        self.pitch = delta.y.atan2(delta.x.hypot(delta.z)).clamp(-1.3, 1.3);
    }
}

fn angle_delta(from: f32, to: f32) -> f32 {
    (to - from + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

// Keep patrols in their own lanes. The intermediate coordinates leave a route past cover and stairs.
const ROUTES: [[[f32; 2]; 4]; ROSTER] = [
    [[0., 21.], [0., 21.], [0., 21.], [0., 21.]],
    [[0., 10.], [4., 13.], [3., 17.], [-4., 15.]],
    [[-10., 7.], [-7., 12.], [-5., 8.], [-7., 3.]],
    [[10., 8.], [7., 12.], [5., 5.], [8., 0.]],
    [[-6., -13.], [-6., -20.], [-3., -18.], [-5., -12.]],
    [[-29., 14.], [-23., 15.], [-21., 7.], [-30., 10.]],
    [[29., 14.], [23., 15.], [21., 7.], [30., 10.]],
    [[-32., -11.], [-32., -3.], [-32., 5.], [-33., 0.]],
    [[32., -11.], [32., -3.], [32., 5.], [33., 0.]],
    [[-22., -7.], [-21., -14.], [-24., -14.], [-24., -7.]],
    [[22., -7.], [21., -14.], [24., -14.], [24., -7.]],
    [[15., -22.], [12., -7.], [10., -11.], [10., -23.]],
    [[-15., -22.], [-12., -8.], [-10., -11.], [-10., -23.]],
    [[0., -23.], [8., -22.], [8., -12.], [-8., -22.]],
];

#[derive(Clone, Copy)]
pub struct Beam {
    pub start: Vec3,
    pub end: Vec3,
    pub life: u32,
    pub impact: bool,
}

#[derive(Clone)]
pub struct Frame {
    pub pilots: [Pilot; ROSTER],
    pub beams: [Option<Beam>; ROSTER],
    pub cargo: [Transform; 3],
    pub elapsed: usize,
    pub camera_bob: f32,
    pub ammo: u32,
    pub reload: u32,
    pub boss_active: bool,
    pub pulse: u32,
    pub last_eliminated: Option<usize>,
    pub last_eliminated_time: usize,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            pilots: std::array::from_fn(|index| {
                let [x, z] = ROUTES[index][0];
                Pilot {
                    position: Vec3::new(
                        x,
                        if matches!(index, 9 | 10) {
                            3.53
                        } else if index == BOSS {
                            1.22
                        } else {
                            0.86
                        },
                        z,
                    ),
                    yaw: if index == 0 {
                        0.0
                    } else {
                        std::f32::consts::PI
                    },
                    pitch: 0.0,
                    health: Kind::of(index).max_health(),
                    cooldown: if index == 0 { 0 } else { 45 + index as u32 * 5 },
                    charge: 0,
                    recoil: 0,
                    damage: 0,
                    hit: 0,
                    leg: 1,
                }
            }),
            beams: [None; ROSTER],
            cargo: [
                transform(Vec3::new(-4., 0.52, 16.)),
                transform(Vec3::new(17., 0.52, 10.)),
                transform(Vec3::new(-17., 0.52, -13.)),
            ],
            elapsed: 0,
            camera_bob: 0.0,
            ammo: MAGAZINE,
            reload: 0,
            boss_active: false,
            pulse: 0,
            last_eliminated: None,
            last_eliminated_time: 0,
        }
    }
}

pub struct Match {
    pub live: Frame,
    pub mode: u32,
    pub review: VecDeque<Frame>,
    pub selected: usize,
    pub index: usize,
    pub playing: bool,
    pub killer: usize,
    pub rules: RelayRules,
    pub death_at: usize,
    after: usize,
    trigger_armed: bool,
    movement: f32,
    // The operator's position one fixed step earlier, which the view glides from.
    pub previous: Vec3,
}

impl Default for Match {
    fn default() -> Self {
        Self {
            live: Frame::default(),
            mode: RelayStatus::READY,
            review: VecDeque::with_capacity(HISTORY + AFTERMATH + 1),
            selected: 0,
            index: 0,
            playing: false,
            killer: 0,
            rules: RelayRules::default(),
            death_at: 0,
            after: 0,
            trigger_armed: false,
            movement: 0.0,
            previous: Frame::default().pilots[0].position,
        }
    }
}

impl Match {
    pub fn visible(&self) -> &Frame {
        if self.mode == RelayStatus::REVIEW {
            &self.review[self.index]
        } else {
            &self.live
        }
    }

    /// Turns the operator by `look` (yaw and pitch in radians) as soon as the input arrives, so
    /// aiming follows the display's frame rate rather than the fixed step.
    pub fn turn(&mut self, look: Vec2) {
        let pilot = &mut self.live.pilots[0];
        pilot.yaw = (pilot.yaw - look.x).rem_euclid(std::f32::consts::TAU);
        pilot.pitch = (pilot.pitch - look.y).clamp(-1.46, 1.46);
    }

    pub fn live_step(&self) -> bool {
        matches!(self.mode, RelayStatus::PLAY | RelayStatus::DOWN)
    }

    pub fn rewind(&mut self, steps: isize) {
        self.playing = false;
        self.index = self
            .index
            .saturating_add_signed(steps)
            .min(self.review.len().saturating_sub(1));
    }

    pub fn toggle_review(&mut self) {
        if self.index + 1 >= self.review.len() {
            self.index = 0;
        }
        self.playing = !self.playing;
    }

    pub fn start(&mut self) {
        self.mode = RelayStatus::PLAY;
        self.trigger_armed = false;
    }

    pub fn reset(&mut self, world: &mut Registry, scene: &Scene) {
        *self = Self::default();
        for (i, entity) in scene.bodies.iter().copied().enumerate() {
            world.insert(
                entity,
                (
                    transform(self.live.pilots[i].position),
                    CharacterInput::default(),
                ),
            );
        }
        for (entity, pose) in scene.cargo_bodies.into_iter().zip(self.live.cargo) {
            world.insert(entity, (pose, Velocity::default()));
        }
    }

    pub fn prepare(&mut self, world: &mut Registry, scene: &Scene, input: &mut Input, dt: f32) {
        if !self.live_step() {
            input.jump = false;
            return;
        }
        let target = self.live.pilots[0].eye(0);
        let paused = self.mode == RelayStatus::DOWN;
        for i in 0..ROSTER {
            let pilot = &mut self.live.pilots[i];
            let (velocity, jump) = if pilot.health == 0 || (i == BOSS && !self.live.boss_active) {
                (Vec3::ZERO, 0.0)
            } else if i == 0 {
                let speed = if input.sprint { 10.0 } else { 7.0 };
                let move_by = Vec3::new(input.movement.x, 0.0, -input.movement.y);
                let velocity =
                    Quat::from_rotation_y(pilot.yaw) * move_by.clamp_length_max(1.0) * speed;
                self.movement = velocity.length();
                (velocity, if input.jump { 5.4 } else { 0.0 })
            } else {
                let can_see = !paused && visible(world, pilot.eye(i), target);
                let velocity = steer(pilot, i, target, can_see, dt, self.live.elapsed);
                (velocity, 0.0)
            };
            world.insert(
                scene.bodies[i],
                (CharacterInput {
                    velocity: velocity.to_array(),
                    jump,
                },),
            );
        }
        input.jump = false;
    }

    pub fn finish(&mut self, world: &mut Registry, scene: &Scene, input: &mut Input) {
        if self.mode == RelayStatus::REVIEW {
            if self.playing && self.index + 1 < self.review.len() {
                self.index += 1;
                self.playing = self.index + 1 < self.review.len();
            }
            return;
        }
        if !self.live_step() {
            input.reload = false;
            input.fire_edge = false;
            return;
        }
        self.live.elapsed += 1;
        self.live.camera_bob = if self.mode == RelayStatus::PLAY {
            (self.live.elapsed as f32 * 0.26).sin() * self.movement * 0.0038
        } else {
            0.0
        };
        self.previous = self.live.pilots[0].position;
        for (i, entity) in scene.bodies.iter().copied().enumerate() {
            let pilot = &mut self.live.pilots[i];
            if pilot.health > 0
                && let Some(pose) = world.get::<Transform>(entity)
            {
                pilot.position = Vec3::from_array(pose.translation);
            }
            pilot.cooldown = pilot.cooldown.saturating_sub(1);
            pilot.recoil = pilot.recoil.saturating_sub(1);
            pilot.damage = pilot.damage.saturating_sub(1);
            pilot.hit = pilot.hit.saturating_sub(1);
            if let Some(beam) = &mut self.live.beams[i] {
                beam.life -= 1;
                if beam.life == 0 {
                    self.live.beams[i] = None;
                }
            }
        }
        self.live.pulse = self.live.pulse.saturating_sub(1);
        for (i, entity) in scene.cargo_bodies.into_iter().enumerate() {
            if let Some(pose) = world.get::<Transform>(entity) {
                self.live.cargo[i] = *pose;
            }
        }

        if self.mode == RelayStatus::PLAY {
            self.operator(world, scene, input);
            if !self.live.boss_active
                && self.live.pilots[1..BOSS]
                    .iter()
                    .all(|pilot| pilot.health == 0)
            {
                self.live.boss_active = true;
                self.live.pilots[BOSS].cooldown = 85;
            }
            for i in 1..ROSTER {
                if self.live.pilots[0].health == 0 {
                    break;
                }
                self.enemy(world, i);
            }
        }

        if self.mode == RelayStatus::DOWN {
            self.after += 1;
            self.review.push_back(self.live.clone());
            if self.after >= AFTERMATH {
                self.mode = RelayStatus::REVIEW;
                self.selected = self.killer;
                self.index = 0;
                self.playing = true;
            }
        } else {
            if self.review.len() == HISTORY {
                self.review.pop_front();
            }
            self.review.push_back(self.live.clone());
            if self.live.pilots[0].health == 0 {
                self.death_at = self.review.len() - 1;
                self.mode = RelayStatus::DOWN;
            } else if self.live.pilots[BOSS].health == 0 {
                self.mode = RelayStatus::CLEAR;
            }
        }
    }

    fn operator(&mut self, world: &mut Registry, scene: &Scene, input: &mut Input) {
        if !input.fire && !input.fire_edge {
            self.trigger_armed = true;
        }
        let fire = self.trigger_armed && (input.fire || input.fire_edge);
        let reload = std::mem::take(&mut input.reload);
        input.fire_edge = false;
        if self.live.reload > 0 {
            self.live.reload -= 1;
            if self.live.reload == 0 {
                self.live.ammo = MAGAZINE;
            }
        } else if self.live.ammo == 0 || (reload && self.live.ammo < MAGAZINE) {
            self.live.reload = RELOAD;
        } else if fire && self.live.pilots[0].cooldown == 0 {
            self.live.ammo -= 1;
            self.live.pilots[0].cooldown = 8;
            let ray = self.live.pilots[0].look() * Vec3::NEG_Z;
            if let Some(hit) = self.fire(world, 0, ray, self.rules.pulse_damage)
                && scene.cargo_bodies.contains(&hit)
                && let Some(velocity) = world.get_mut::<Velocity>(hit)
            {
                let linear = Vec3::from_array(velocity.linear);
                velocity.linear = (linear + ray * 4.5 + Vec3::Y * 0.65)
                    .clamp_length_max(12.0)
                    .to_array();
            }
        }
    }

    fn enemy(&mut self, world: &Registry, index: usize) {
        let kind = Kind::of(index);
        let pilot = self.live.pilots[index];
        if pilot.health == 0 || (kind == Kind::Warden && !self.live.boss_active) {
            return;
        }
        let origin = pilot.eye(index);
        let target = self.live.pilots[0].eye(0);
        let range = match kind {
            Kind::Skimmer => 16.0,
            Kind::Lancer => 32.0,
            Kind::Warden => 39.0,
            _ => 23.0,
        };
        let can_fire = origin.distance(target) < range && visible(world, origin, target);
        let enraged = kind == Kind::Warden && pilot.health <= BOSS_HEALTH / 2;
        if pilot.charge > 0 {
            self.live.pilots[index].charge -= 1;
            if pilot.charge == 1 {
                if kind == Kind::Warden {
                    self.live.pulse = 27;
                    if origin.distance(target) < if enraged { 16.0 } else { 12.0 } && can_fire {
                        self.damage(0, index, if enraged { 43 } else { 32 });
                        self.live.pilots[index].recoil = 9;
                    }
                } else {
                    self.fire(world, index, pilot.look() * Vec3::NEG_Z, 26);
                }
                self.live.pilots[index].cooldown = if enraged { 83 } else { 132 };
            }
        } else if can_fire && pilot.cooldown == 0 {
            match kind {
                Kind::Warden if origin.distance(target) < 18.0 => {
                    self.live.pilots[index].charge = if enraged { 54 } else { 79 };
                }
                Kind::Lancer => {
                    let pilot = &mut self.live.pilots[index];
                    pilot.aim(target, index, std::f32::consts::PI);
                    pilot.charge = 44;
                }
                _ => {
                    let phase = (self.live.elapsed + index * 31) as f32;
                    let aim_error =
                        Vec3::new((phase * 0.41).sin(), (phase * 0.28).cos() * 0.35, 0.0);
                    let aim = (pilot.look() * Vec3::NEG_Z + aim_error * 0.024).normalize_or_zero();
                    let (damage, cooldown) = match kind {
                        Kind::Skimmer => (8, 50),
                        Kind::Warden if enraged => (16, 36),
                        Kind::Warden => (14, 65),
                        _ => (
                            13,
                            if (self.live.elapsed / 25 + index).is_multiple_of(3) {
                                23
                            } else {
                                83
                            },
                        ),
                    };
                    self.fire(world, index, aim, damage);
                    self.live.pilots[index].cooldown = cooldown + index as u32 % 9;
                }
            }
        }
    }

    // Stops at the nearest solid body or damageable pilot, whichever the ray meets first.
    fn fire(
        &mut self,
        world: &Registry,
        source: usize,
        direction: Vec3,
        damage: u32,
    ) -> Option<Entity> {
        let start = self.live.pilots[source].eye(source);
        let physics = physics_of(world);
        let obstruction = cast(physics.as_deref(), start, direction, RANGE);
        let mut nearest = obstruction.as_ref().map_or(RANGE, |h| h.distance);
        let mut target = None;
        for (i, pilot) in self.live.pilots.iter().copied().enumerate() {
            if (source == 0) == (i == 0)
                || pilot.health == 0
                || (i == BOSS && !self.live.boss_active)
            {
                continue;
            }
            let center = pilot.position + Vec3::Y * 0.2;
            let radius = if i == BOSS { 1.04 } else { 0.70 };
            if let Some(distance) = ray_target(start, direction, center, radius)
                && distance < nearest
            {
                nearest = distance;
                target = Some(i);
            }
        }
        if let Some(i) = target {
            self.damage(i, source, damage);
        }
        self.live.pilots[source].recoil = 7;
        self.live.beams[source] = Some(Beam {
            start,
            end: start + direction * nearest,
            life: 7,
            impact: target.is_some() || obstruction.is_some(),
        });
        obstruction.filter(|_| target.is_none()).map(|h| h.entity)
    }

    fn damage(&mut self, target: usize, source: usize, amount: u32) {
        let pilot = &mut self.live.pilots[target];
        pilot.damage = 22;
        pilot.health = pilot.health.saturating_sub(amount);
        if source == 0 {
            self.live.pilots[0].hit = 12;
            if self.live.pilots[target].health == 0 {
                self.live.last_eliminated = Some(target);
                self.live.last_eliminated_time = self.live.elapsed;
                self.live.pilots[0].health = (self.live.pilots[0].health
                    + self.rules.shield_recovery)
                    .min(Kind::Operator.max_health());
            }
        } else if pilot.health == 0 {
            self.killer = source;
        }
    }
}

fn steer(
    pilot: &mut Pilot,
    index: usize,
    target: Vec3,
    tracking: bool,
    dt: f32,
    elapsed: usize,
) -> Vec3 {
    let kind = Kind::of(index);
    let [x, z] = ROUTES[index][pilot.leg];
    let waypoint = Vec3::new(x, pilot.position.y, z);
    let position = pilot.position;
    let offset = |point: Vec3| (point - position) * Vec3::new(1., 0., 1.);
    let direction = offset(waypoint);
    if direction.length() < 1.0 {
        pilot.leg = (pilot.leg + 1) % ROUTES[index].len();
    }
    if (kind == Kind::Lancer || kind == Kind::Warden) && pilot.charge > 0 {
        return Vec3::ZERO;
    }
    let pursue = tracking && pilot.eye(index).distance(target) < 26.0;
    pilot.aim(
        if pursue {
            target
        } else {
            waypoint + Vec3::Y * Kind::of(index).eye_height()
        },
        index,
        dt * 7.5,
    );
    let toward = offset(target).normalize_or_zero();
    let strafe = Vec3::Y.cross(toward);
    let weave = ((elapsed + index * 27) as f32 * 0.047).sin();
    match kind {
        Kind::Skimmer if pursue => {
            toward
                * if offset(target).length() > 8.0 {
                    5.1
                } else {
                    -1.7
                }
                + strafe * (3.5 * weave)
        }
        Kind::Warden if pursue => {
            toward
                * if offset(target).length() > 13.0 {
                    4.7
                } else {
                    -1.0
                }
                + strafe * (3.7 * weave)
        }
        Kind::Sentinel if pursue => strafe * (2.25 * weave),
        Kind::Lancer if pursue => Vec3::ZERO,
        _ => direction.normalize_or_zero() * if kind == Kind::Skimmer { 5.5 } else { 3.3 },
    }
}

pub fn transform(position: Vec3) -> Transform {
    Transform {
        translation: position.to_array(),
        ..Transform::default()
    }
}

fn cast(
    physics: Option<&Physics>,
    start: Vec3,
    direction: Vec3,
    length: f32,
) -> Option<luna_physics_module::RayHit> {
    physics?.raycast(
        Vec3A::from(start),
        Vec3A::from(direction),
        length,
        QueryFilter {
            layers: 0,
            ignore_sensors: true,
        },
    )
}

fn visible(world: &Registry, start: Vec3, end: Vec3) -> bool {
    let delta = end - start;
    cast(physics_of(world).as_deref(), start, delta, delta.length()).is_none()
}

fn ray_target(start: Vec3, direction: Vec3, center: Vec3, radius: f32) -> Option<f32> {
    let to_center = center - start;
    let forward = to_center.dot(direction);
    let d2 = to_center.length_squared() - forward * forward;
    (forward > 0.0 && d2 < radius * radius)
        .then(|| (forward - (radius * radius - d2).sqrt()).max(0.0))
}
