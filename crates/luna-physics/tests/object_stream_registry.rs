//! Types defined outside the physics crate join object streams through the registry.

use std::sync::Arc;

use glam::{Quat, Vec3A};
use luna_physics::body::{Body, BodyCreationSettings, MotionType};
use luna_physics::constraints::{
    AnyConstraintSettings, Constraint, ConstraintSettings, TwoBodyConstraintSettings,
    UserConstraintSettings,
};
use luna_physics::layers::{CollisionGroup, GroupFilter};
use luna_physics::material::PhysicsMaterial;
use luna_physics::object_stream::{
    StreamType, read_object, register_class, register_constraint, register_group_filter,
    register_material, register_shape_settings, write_object,
};
use luna_physics::scene::PhysicsScene;
use luna_physics::shape::{CapsuleShape, ShapeResult, ShapeSettings, ShapeSubType};

/// A shape settings type of the application.
#[derive(Debug, Default)]
struct PillSettings {
    user_data: u64,
    radius: f32,
    material: Option<Arc<dyn PhysicsMaterial>>,
}

impl ShapeSettings for PillSettings {
    fn create(&self) -> ShapeResult {
        Ok(Arc::new(CapsuleShape::new(2.0 * self.radius, self.radius)))
    }
}

luna_physics::os_class!(PillSettings = "PillSettings" {
    "mUserData": user_data,
    "mRadius": radius,
    "mMaterial": material,
});

/// A material type of the application.
#[derive(Debug, Default)]
struct Ice {
    slipperiness: f32,
}

impl PhysicsMaterial for Ice {}

luna_physics::os_class!(Ice = "Ice" {
    "mSlipperiness": slipperiness,
});

#[derive(Debug, Default, PartialEq)]
struct SpawnPoint {
    position: Vec3A,
    team: u32,
}

luna_physics::os_class!(SpawnPoint = "SpawnPoint" {
    "mPosition": position,
    "mTeam": team,
});

/// A main object of the application that embeds its own and the crate's types.
struct Level {
    name: String,
    spawns: Vec<SpawnPoint>,
    bodies: Vec<BodyCreationSettings>,
}

luna_physics::os_class!(Level = "Level" {
    "mName": name,
    "mSpawns": spawns,
    "mBodies": bodies,
} new = Level { name: String::new(), spawns: Vec::new(), bodies: Vec::new() };);

fn register() {
    register_class::<SpawnPoint>();
    register_class::<Level>();
    register_shape_settings::<PillSettings>();
    register_material::<Ice>();
}

#[test]
fn registered_types_read_and_write_in_both_formats() {
    register();
    let pill: Arc<dyn ShapeSettings> = Arc::new(PillSettings {
        user_data: 7,
        radius: 0.25,
        material: Some(Arc::new(Ice { slipperiness: 0.9 })),
    });
    let mut body = BodyCreationSettings::new(
        pill.create().unwrap(),
        Default::default(),
        Quat::IDENTITY,
        MotionType::Dynamic,
        0,
    );
    body.shape_settings = Some(pill);
    let level = Level {
        name: "Arena".into(),
        spawns: vec![
            SpawnPoint {
                position: Vec3A::new(1.0, 2.0, 3.0),
                team: 1,
            },
            SpawnPoint {
                position: Vec3A::new(-1.0, 0.0, 0.5),
                team: 2,
            },
        ],
        bodies: vec![body],
    };
    for stream_type in [StreamType::Text, StreamType::Binary] {
        let data = write_object(&level, stream_type).unwrap();
        let back: Level = read_object(&data).unwrap();
        assert_eq!(back.name, "Arena");
        assert_eq!(back.spawns, level.spawns);
        let body = &back.bodies[0];
        assert_eq!(body.shape.sub_type(), ShapeSubType::Capsule);
        let settings = body.shape_settings.as_ref().unwrap();
        let pill = (settings.as_ref() as &dyn std::any::Any)
            .downcast_ref::<PillSettings>()
            .expect("the application's shape settings");
        assert_eq!((pill.user_data, pill.radius), (7, 0.25));
        let ice = pill.material.as_ref().unwrap();
        let ice = (ice.as_ref() as &dyn std::any::Any)
            .downcast_ref::<Ice>()
            .expect("the application's material");
        assert_eq!(ice.slipperiness, 0.9);
        assert_eq!(write_object(&back, stream_type).unwrap(), data);
    }
}

#[test]
fn registering_twice_changes_nothing() {
    register();
    register();
    let spawn = SpawnPoint {
        position: Vec3A::X,
        team: 3,
    };
    let data = write_object(&spawn, StreamType::Text).unwrap();
    assert_eq!(read_object::<SpawnPoint>(&data).unwrap(), spawn);
}

/// Settings of a constraint type of the application.
#[derive(Clone, Debug, Default)]
struct TetherSettings {
    common: ConstraintSettings,
    length: f32,
}

impl TwoBodyConstraintSettings for TetherSettings {
    fn create(&self, _: &Body, _: &Body) -> Box<dyn Constraint> {
        unimplemented!("only streamed")
    }
}

impl UserConstraintSettings for TetherSettings {
    fn common(&self) -> &ConstraintSettings {
        &self.common
    }
    fn common_mut(&mut self) -> &mut ConstraintSettings {
        &mut self.common
    }
    fn clone_box(&self) -> Box<dyn UserConstraintSettings> {
        Box::new(self.clone())
    }
}

luna_physics::os_class!(TetherSettings = "TetherSettings" [common] {
    "mLength": length,
});

#[test]
fn registered_constraint_settings_stream_in_scenes() {
    register_constraint::<TetherSettings>();
    let ball = BodyCreationSettings::new(
        Arc::new(CapsuleShape::new(0.5, 0.25)),
        Default::default(),
        Quat::IDENTITY,
        MotionType::Dynamic,
        0,
    );
    let mut scene = PhysicsScene::new();
    scene.add_body(ball.clone());
    scene.add_body(ball);
    let mut tether = TetherSettings {
        length: 2.5,
        ..Default::default()
    };
    tether.common.constraint_priority = 4;
    scene.add_constraint(AnyConstraintSettings::User(Box::new(tether)), 0, 1);
    for stream_type in [StreamType::Text, StreamType::Binary] {
        let data = write_object(&scene, stream_type).unwrap();
        let back: PhysicsScene = read_object(&data).unwrap();
        let AnyConstraintSettings::User(user) = &back.constraints[0].settings else {
            panic!("{:?}", back.constraints[0].settings);
        };
        let tether = (user.as_ref() as &dyn std::any::Any)
            .downcast_ref::<TetherSettings>()
            .expect("the application's constraint settings");
        assert_eq!((tether.length, tether.common.constraint_priority), (2.5, 4));
        assert_eq!(write_object(&back, stream_type).unwrap(), data);
    }
}

/// A group filter type of the application: bodies of the same team do not collide.
#[derive(Debug, Default)]
struct TeamFilter {
    num_teams: u32,
}

impl GroupFilter for TeamFilter {
    fn can_collide(&self, group1: &CollisionGroup, group2: &CollisionGroup) -> bool {
        group1.group_id != group2.group_id
    }
}

luna_physics::os_class!(TeamFilter = "TeamFilter" {
    "mNumTeams": num_teams,
});

/// A reference file of this build's precision.
fn reference(name: &str, ext: &str) -> Vec<u8> {
    let precision = if cfg!(feature = "double-precision") {
        ".double"
    } else {
        ""
    };
    let file = format!(
        "{}/tests/assets/jolt/reference/{name}{precision}.{ext}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&file).unwrap_or_else(|e| panic!("{file}: {e}"))
}

#[test]
fn application_classes_read_and_write_like_the_reference_engine() {
    register_constraint::<TetherSettings>();
    register_group_filter::<TeamFilter>();
    for (ext, stream_type) in [("tof", StreamType::Text), ("bof", StreamType::Binary)] {
        let expected = reference("user_classes", ext);
        let scene: PhysicsScene = read_object(&expected).unwrap();
        let AnyConstraintSettings::User(user) = &scene.constraints[0].settings else {
            panic!("{:?}", scene.constraints[0].settings);
        };
        let tether = (user.as_ref() as &dyn std::any::Any)
            .downcast_ref::<TetherSettings>()
            .expect("the application's constraint settings");
        assert_eq!(tether.length, 2.5);
        assert_eq!(tether.common.constraint_priority, 4);
        assert_eq!(tether.common.user_data, 7);
        let groups: Vec<&CollisionGroup> =
            scene.bodies.iter().map(|b| &b.collision_group).collect();
        let filter = groups[0].group_filter.as_ref().unwrap();
        assert!(Arc::ptr_eq(
            filter,
            groups[1].group_filter.as_ref().unwrap()
        ));
        let teams = (filter.as_ref() as &dyn std::any::Any)
            .downcast_ref::<TeamFilter>()
            .expect("the application's group filter");
        assert_eq!(teams.num_teams, 4);
        assert!(groups[0].can_collide(groups[1]));
        assert!(!groups[0].can_collide(groups[0]));
        let written = write_object(&scene, stream_type).unwrap();
        if stream_type == StreamType::Text {
            assert_eq!(
                String::from_utf8_lossy(&written),
                String::from_utf8_lossy(&expected)
            );
        }
        assert!(written == expected, "{ext} differs");
    }
}
