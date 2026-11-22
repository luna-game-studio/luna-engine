use glam::{EulerRot, Quat, Vec3};
use luna::luna_renderer::{
    BloomSettings, Camera, DirectionalLight, Fog, Material, MeshInstance, PointLight,
    RenderSettings, Sky,
};
use luna::luna_scene::{Name, Transform, load_path};
use luna::{Entity, Registry};
use luna_physics_module::character::{Character, CharacterInput};
use luna_physics_module::{MotionType, RigidBody, ShapeDesc, Velocity, spawn_body, spawn_shape};

use super::RelayStatus;
use super::match_play::{BOSS, BOSS_HEALTH, Frame, Kind, Match, ROSTER, transform};

#[derive(Clone, Copy)]
struct Drawing {
    entity: Entity,
    mesh: MeshInstance,
}

impl Drawing {
    fn new(world: &mut Registry, mesh: MeshInstance) -> Self {
        let entity = world.spawn((Transform::default(), MeshInstance { mesh: None, ..mesh }));
        Self { entity, mesh }
    }

    fn show(self, world: &mut Registry, pose: Option<Transform>) {
        if let Some(pose) = pose {
            world.insert(self.entity, (pose, self.mesh));
        } else if let Some(mesh) = world.get_mut::<MeshInstance>(self.entity) {
            mesh.mesh = None;
        }
    }
}

pub struct Scene {
    pub camera: Entity,
    pub bodies: [Entity; ROSTER],
    pub cargo_bodies: [Entity; 3],
    pilots: [Drawing; ROSTER],
    cargo: [Drawing; 3],
    weapon: Drawing,
    warden_weapon: Drawing,
    beams: [Drawing; ROSTER],
    impacts: [Drawing; ROSTER],
    pulse: Drawing,
}

impl Scene {
    pub fn load(world: &mut Registry, state: &Frame) -> Result<Self, String> {
        let asset = load_path(world, "relay/equipment.glb")?;
        let mut meshes = std::collections::BTreeMap::new();
        for entity in world.descendants(asset) {
            if let (Some(n), Some(mesh)) =
                (world.get::<Name>(entity), world.get::<MeshInstance>(entity))
                && let Some(name) = world.symbol_name(luna::luna_ecs::Symbol(n.name))
            {
                meshes.insert(name.to_string(), *mesh);
            }
        }
        for name in [
            "Operator",
            "Sentinel",
            "Skimmer",
            "Lancer",
            "Warden",
            "Cargo",
            "Emitter",
            "BossEmitter",
            "Beam",
            "Impact",
            "Ring",
        ] {
            if !meshes.contains_key(name) {
                return Err(format!("relay equipment has no {name} mesh"));
            }
        }
        let capsule = ShapeDesc::Capsule {
            half_height: 0.41,
            radius: 0.44,
        }
        .create()?;
        let boss_capsule = ShapeDesc::Capsule {
            half_height: 0.60,
            radius: 0.61,
        }
        .create()?;
        let capsule = spawn_shape(world, &capsule);
        let boss_capsule = spawn_shape(world, &boss_capsule);
        let bodies = std::array::from_fn(|i| {
            world.spawn((
                transform(state.pilots[i].position),
                Character {
                    shape: Some(if i == BOSS { boss_capsule } else { capsule }),
                    inner_body: false,
                    step_up: 0.44,
                    ..Character::default()
                },
                CharacterInput::default(),
                MeshInstance {
                    mesh: None,
                    material: None,
                },
            ))
        });
        let mut cargo_bodies = Vec::new();
        for pose in state.cargo {
            cargo_bodies.push(spawn_body(
                world,
                ShapeDesc::Box {
                    half_extents: [0.49; 3],
                },
                RigidBody {
                    motion_type: MotionType::Dynamic as u32,
                    ..RigidBody::default()
                },
                pose,
                Velocity::default(),
            )?);
        }
        for &body in &cargo_bodies {
            world.insert(
                body,
                (MeshInstance {
                    mesh: None,
                    material: None,
                },),
            );
        }
        let deck_paints = [
            [0.8, 0.24, 0.1, 1.0],
            [0.15, 0.51, 0.54, 1.0],
            [0.4, 0.51, 0.64, 1.0],
            [0.6, 0.69, 0.7, 1.0],
            [0.2, 0.36, 0.48, 1.0],
        ];
        let materials = deck_paints.map(|base_color| {
            Some(world.spawn((Material {
                base_color,
                ..Material::default()
            },)))
        });
        world.spawn((crate::Looks {
            sphere: meshes["Impact"].mesh,
            cube: meshes["Cargo"].mesh,
            materials,
            cloth: materials[3],
            tire: materials[4],
        },));
        let camera = world.spawn((
            transform(state.pilots[0].eye(0)),
            Camera {
                fov_y: 1.12,
                near: 0.055,
                ..Camera::default()
            },
        ));
        let weapon = Drawing::new(world, meshes["Emitter"]);
        let warden_weapon = Drawing::new(world, meshes["BossEmitter"]);
        for drawing in [weapon, warden_weapon] {
            world
                .attach(drawing.entity, camera, None)
                .map_err(|e| e.to_string())?;
        }
        lights(world);
        let pilots = std::array::from_fn(|i| Drawing::new(world, meshes[Kind::of(i).model()]));
        let cargo = std::array::from_fn(|_| Drawing::new(world, meshes["Cargo"]));
        let beams = std::array::from_fn(|i| {
            let material = effect(world, Kind::of(i).color(), 1.9);
            Drawing::new(
                world,
                MeshInstance {
                    material: Some(material),
                    ..meshes["Beam"]
                },
            )
        });
        let impacts = std::array::from_fn(|i| {
            Drawing::new(
                world,
                MeshInstance {
                    material: beams[i].mesh.material,
                    ..meshes["Impact"]
                },
            )
        });
        let pulse_material = effect(world, Kind::Warden.color(), 0.85);
        let pulse = Drawing::new(
            world,
            MeshInstance {
                material: Some(pulse_material),
                ..meshes["Ring"]
            },
        );
        Ok(Self {
            camera,
            bodies,
            cargo_bodies: cargo_bodies.try_into().unwrap(),
            pilots,
            cargo,
            weapon,
            warden_weapon,
            beams,
            impacts,
            pulse,
        })
    }

    pub fn draw(&self, world: &mut Registry, game: &Match) {
        let record = game.visible();
        let review = game.mode == RelayStatus::REVIEW;
        let systems = game.mode == RelayStatus::SYSTEMS;
        let spectator =
            systems || game.mode == RelayStatus::READY || game.mode == RelayStatus::CLEAR;
        let view = if review { game.selected } else { 0 };
        let pilot = record.pilots[view];
        let bob = if view == 0 { record.camera_bob } else { 0.0 };
        let recoil = pilot.recoil as f32 / 7.0;
        let eye = pilot.eye(view) + Vec3::Y * bob;
        let look = pilot.look();
        let camera = if systems {
            Transform {
                translation: [47.0, 3.65, 16.25],
                rotation: Quat::from_rotation_x(-0.18).to_array(),
                ..Transform::default()
            }
        } else if spectator {
            Transform {
                translation: [-13., 7.1, 14.],
                rotation: Quat::from_euler(EulerRot::YXZ, -0.47, -0.25, 0.0).to_array(),
                ..Transform::default()
            }
        } else {
            Transform {
                translation: eye.to_array(),
                rotation: look.to_array(),
                ..Transform::default()
            }
        };
        world.insert(self.camera, (camera,));

        let crank = record.reload as f32 / 66.0;
        let reload_angle = if view == 0 {
            (std::f32::consts::PI * crank).sin()
        } else {
            0.0
        };
        let gun = Transform {
            translation: [
                0.27,
                -0.268 - reload_angle * 0.18 - bob,
                -0.62 + recoil * 0.085,
            ],
            rotation: Quat::from_euler(
                EulerRot::XYZ,
                reload_angle * -0.56 + recoil * 0.075,
                -0.06,
                reload_angle * 0.4,
            )
            .to_array(),
            scale: [0.63; 3],
        };
        let weapon_visible = !spectator && pilot.health > 0;
        self.weapon
            .show(world, (weapon_visible && view != BOSS).then_some(gun));
        self.warden_weapon
            .show(world, (weapon_visible && view == BOSS).then_some(gun));

        for (i, pilot) in record.pilots.iter().copied().enumerate() {
            let dead = pilot.health == 0;
            let size = if i == BOSS { 1.76 } else { 1.0 };
            let y = if dead { 0.51 } else { 0.0 };
            let rotation = Quat::from_rotation_y(pilot.yaw)
                * Quat::from_rotation_z(if dead { 0.85 } else { 0.0 });
            let mut pose = transform(pilot.position - Vec3::Y * y);
            pose.scale = [size; 3];
            pose.rotation = rotation.to_array();
            self.pilots[i].show(world, (i != view || spectator).then_some(pose));

            let beam = record.beams[i].map(|b| {
                let muzzle = pilot.look() * Vec3::new(0.25, -0.23, -0.42);
                line(
                    b.start + muzzle,
                    b.end,
                    if i == BOSS { 0.064 } else { 0.037 },
                )
            });
            let guide = (pilot.charge > 0 && Kind::of(i) == Kind::Lancer).then(|| {
                let at = pilot.eye(i);
                line(at, at + (pilot.look() * Vec3::NEG_Z) * 32.0, 0.012)
            });
            self.beams[i].show(world, beam.or(guide));

            let impact = record.beams[i]
                .filter(|beam| beam.impact)
                .map(|beam| Transform {
                    scale: [0.09 + beam.life as f32 * 0.023; 3],
                    ..transform(beam.end)
                });
            self.impacts[i].show(world, impact);
        }
        for (drawing, pose) in self.cargo.into_iter().zip(record.cargo) {
            drawing.show(world, Some(pose));
        }

        let boss = record.pilots[BOSS];
        let radius = if boss.health <= BOSS_HEALTH / 2 {
            16.0
        } else {
            12.0
        };
        let r = if record.pulse > 0 {
            radius * (1.0 - record.pulse as f32 / 29.0)
        } else {
            radius
        };
        let mut ring = transform(Vec3::new(boss.position.x, 0.08, boss.position.z));
        ring.scale = [r * 2.0, 0.36, r * 2.0];
        self.pulse
            .show(world, (boss.charge > 0 || record.pulse > 0).then_some(ring));
    }
}

fn line(from: Vec3, to: Vec3, width: f32) -> Transform {
    let length = (to - from).length();
    let rotation = (to - from)
        .try_normalize()
        .map_or(Quat::IDENTITY, |dir| Quat::from_rotation_arc(Vec3::Y, dir));
    Transform {
        translation: ((from + to) / 2.0).to_array(),
        rotation: rotation.to_array(),
        scale: [width, length.max(0.005), width],
    }
}

fn effect(world: &mut Registry, color: [f32; 3], gain: f32) -> Entity {
    world.spawn((Material {
        base_color: [color[0], color[1], color[2], 0.77],
        emissive: color.map(|x| x * gain),
        blend: Material::ADD,
        shading: Material::UNLIT,
        ..Material::default()
    },))
}

fn lights(world: &mut Registry) {
    world.spawn((
        Sky {
            zenith: [0.075, 0.12, 0.21],
            horizon: [0.36, 0.50, 0.61],
            atmosphere: 0.28,
            sun_disc: 0.018,
            cloud_coverage: 0.22,
            ..Sky::default()
        },
        Fog {
            density: 0.012,
            color: [0.24, 0.40, 0.54],
            height: 0.0,
            height_falloff: 0.18,
            start_distance: 14.0,
            max_opacity: 0.50,
            shadows: false,
            ..Fog::default()
        },
    ));
    world.spawn((
        Transform {
            rotation: Quat::from_euler(EulerRot::YXZ, -0.72, -0.80, 0.0).to_array(),
            ..Transform::default()
        },
        DirectionalLight {
            color: [0.74, 0.86, 1.0],
            illuminance: 3.4,
            shadow_distance: 70.0,
            shadow_strength: 0.76,
            ..DirectionalLight::default()
        },
    ));
    for (at, color, intensity, range) in [
        ([0., 4.4, -6.], [0.15, 1.0, 0.79], 128.0, 17.0),
        ([-20., 4.5, -7.], [0.17, 0.86, 1.0], 74.0, 16.0),
        ([20., 4.5, -7.], [1.0, 0.49, 0.12], 94.0, 16.0),
        ([0., 3.9, -24.], [1.0, 0.32, 0.12], 126.0, 19.0),
        ([0., 4.9, 21.], [0.32, 1.0, 0.74], 61.0, 17.0),
    ] {
        world.spawn((
            transform(Vec3::from_array(at)),
            PointLight {
                color,
                intensity,
                range,
                cast_shadows: false,
                ..PointLight::default()
            },
        ));
    }
    let settings = world.singleton("luna.renderer");
    world.insert(
        settings,
        (
            BloomSettings {
                bloom_intensity: 0.18,
                ..BloomSettings::default()
            },
            RenderSettings {
                shadow_map_size: 1024,
                shadow_cascades: 3,
                ..RenderSettings::default()
            },
        ),
    );
}
