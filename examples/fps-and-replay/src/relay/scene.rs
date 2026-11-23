use glam::{EulerRot, Quat, Vec3};
use luna::luna_renderer::{
    AmbientOcclusionSettings, AntialiasingSettings, BloomSettings, Camera, CameraArtifactsSettings,
    ColorGradingSettings, DirectionalLight, Fog, Material, MeshInstance, PointLight,
    ReflectionSettings, RenderSettings, Sky,
};
use luna::luna_scene::{Name, Transform, load_path};
use luna::{Entity, Registry};
use luna_physics_module::character::{Character, CharacterInput};
use luna_physics_module::{MotionType, RigidBody, ShapeDesc, Velocity, spawn_body, spawn_shape};

use super::RelayStatus;
use super::match_play::{BOSS, BOSS_HEALTH, Frame, Kind, Match, RELOAD, ROSTER, transform};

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
    weapons: [Drawing; Kind::ALL.len()],
    beams: [Drawing; ROSTER],
    flashes: [Drawing; ROSTER],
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
        for name in Kind::ALL
            .into_iter()
            .flat_map(|kind| [kind.model(), kind.view_model()])
            .chain(["Cargo", "Beam", "Impact", "Ring"])
        {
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
        let weapons = Kind::ALL.map(|kind| Drawing::new(world, meshes[kind.view_model()]));
        for drawing in weapons {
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
        let beam_points = |world: &mut Registry| {
            std::array::from_fn(|i: usize| {
                Drawing::new(
                    world,
                    MeshInstance {
                        material: beams[i].mesh.material,
                        ..meshes["Impact"]
                    },
                )
            })
        };
        let flashes = beam_points(world);
        let impacts = beam_points(world);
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
            weapons,
            beams,
            flashes,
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
        let bob = if view == 0 { record.camera_bob } else { 0.0 };
        let mut pilot = record.pilots[view];
        let recoil = pilot.recoil as f32 / 7.0;
        if game.mode == RelayStatus::PLAY && view == 0 {
            // Glide between the last two fixed steps so movement is smooth above 60 Hz.
            let alpha = world
                .find_singleton(luna::luna_app::CORE)
                .and_then(|e| world.get::<luna::luna_ecs::FixedTime>(e))
                .map_or(1.0, |t| t.alpha.clamp(0.0, 1.0) as f32);
            pilot.position = game.previous.lerp(pilot.position, alpha);
        }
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
                translation: [-5.0, 2.9, 14.5],
                rotation: Quat::from_euler(EulerRot::YXZ, -0.06, 0.09, 0.0).to_array(),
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

        let crank = record.reload as f32 / RELOAD as f32;
        let reload_angle = if view == 0 {
            (std::f32::consts::PI * crank).sin()
        } else {
            0.0
        };
        let gun = Transform {
            translation: [
                0.19,
                -0.225 - reload_angle * 0.18 - bob,
                -0.5 + recoil * 0.06,
            ],
            rotation: Quat::from_euler(
                EulerRot::XYZ,
                reload_angle * -0.56 + recoil * 0.075 + 0.01,
                0.1,
                reload_angle * 0.4,
            )
            .to_array(),
            scale: [0.5; 3],
        };
        let weapon_visible = !spectator && pilot.health > 0;
        for (kind, weapon) in Kind::ALL.into_iter().zip(self.weapons) {
            weapon.show(
                world,
                (weapon_visible && Kind::of(view) == kind).then_some(gun),
            );
        }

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

            let muzzle = pilot.look() * Vec3::new(0.25, -0.23, -0.42);
            let beam = record.beams[i].map(|b| {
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
            let flash = record.beams[i].filter(|b| b.life >= 5).map(|b| {
                let size = (b.life - 4) as f32 * 0.035;
                Transform {
                    scale: [size, size, size * 1.8],
                    rotation: pilot.look().to_array(),
                    ..transform(b.start + muzzle)
                }
            });
            self.flashes[i].show(world, flash);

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
    // Dusk over the harbour: a low sun in the west-southwest under a clearing sky.
    world.spawn((
        Sky {
            zenith: [0.025, 0.06, 0.18],
            horizon: [0.70, 0.42, 0.34],
            atmosphere: 0.85,
            sun_disc: 0.018,
            cloud_coverage: 0.22,
            cloud_scale: 2.2,
            ..Sky::default()
        },
        Fog {
            density: 0.010,
            color: [0.36, 0.31, 0.36],
            height: 0.0,
            height_falloff: 0.09,
            start_distance: 24.0,
            max_opacity: 0.72,
            cutoff_distance: 230.0,
            shadows: false,
        },
    ));
    world.spawn((
        Transform {
            rotation: Quat::from_euler(EulerRot::YXZ, -1.22, -0.27, 0.0).to_array(),
            ..Transform::default()
        },
        DirectionalLight {
            color: [1.0, 0.64, 0.40],
            illuminance: 3.4,
            shadow_distance: 90.0,
            shadow_strength: 0.9,
            ..DirectionalLight::default()
        },
    ));
    // Each light sits at a fixture of the station model.
    let mint = [0.22, 1.0, 0.82];
    let amber = [1.0, 0.55, 0.22];
    let work = [1.0, 0.88, 0.72];
    let mut points = vec![
        ([0., 4.8, -6.], mint, 260.0, 14.0),
        ([0., 10.7, -6.], mint, 60.0, 8.0),
        ([0., 2.0, -2.2], mint, 50.0, 7.0),
        ([0., 7.4, -25.6], [1.0, 0.12, 0.06], 180.0, 16.0),
        ([-11.5, 2.8, -22.3], amber, 50.0, 7.0),
        ([11.5, 2.8, -22.3], amber, 50.0, 7.0),
        ([0., 4.7, 22.4], work, 90.0, 11.0),
        ([-26.6, 2.6, 15.5], work, 120.0, 11.0),
        ([26.6, 2.6, 15.5], work, 120.0, 11.0),
        ([-31.6, 4.4, 4.0], work, 110.0, 12.0),
        ([31.6, 4.4, 4.0], work, 110.0, 12.0),
        ([-0.0, 2.2, -15.9], [0.8, 0.85, 0.8], 60.0, 9.0),
    ];
    for side in [-1.0f32, 1.0] {
        let accent = if side < 0.0 { mint } else { amber };
        points.push(([side * 23.0, 5.7, -16.4], work, 70.0, 10.0));
        points.push(([side * 23.0, 5.7, -3.6], work, 70.0, 10.0));
        points.push(([side * 10.0, 3.5, -16.0], accent, 40.0, 6.0));
        points.push(([side * 10.0, 3.5, 4.0], accent, 40.0, 6.0));
        points.push(([side * 6.0, 8.2, 9.0], work, 60.0, 10.0));
        points.push(([side * 6.0, 8.2, 24.5], work, 60.0, 10.0));
        points.push(([side * 7.5, 2.6, 22.2], mint, 30.0, 5.0));
    }
    for (at, color, intensity, range) in points {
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
                bloom_intensity: 0.32,
                bloom_threshold: 1.2,
                ..BloomSettings::default()
            },
            RenderSettings {
                shadow_map_size: 2048,
                shadow_cascades: 3,
                ..RenderSettings::default()
            },
            AntialiasingSettings {
                antialiasing: 1,
                sharpen: 0.2,
                ..AntialiasingSettings::default()
            },
            AmbientOcclusionSettings {
                ambient_occlusion: 0.6,
                ao_radius: 0.8,
                ..AmbientOcclusionSettings::default()
            },
            ReflectionSettings {
                reflections: 0.55,
                reflection_distance: 24.0,
                reflection_roughness: 0.45,
                ..ReflectionSettings::default()
            },
            ColorGradingSettings {
                contrast: 1.07,
                saturation: 1.08,
                ..ColorGradingSettings::default()
            },
            CameraArtifactsSettings {
                vignette: 0.28,
                lens_flare: 0.25,
                ..CameraArtifactsSettings::default()
            },
        ),
    );
}
