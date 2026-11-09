//! The `luna_physics_*` functions for constraints, characters, vehicles, soft bodies, ragdolls,
//! hair and collision layers.

use std::ptr;

use luna_capi::*;
use serde_json::Value;

struct App(*mut LunaApp);

impl App {
    fn with_physics() -> Self {
        let mut app = ptr::null_mut();
        assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
        assert_eq!(unsafe { luna_physics_add_module(app) }, LUNA_OK);
        App(app)
    }

    fn update(&self, frames: u32) {
        for _ in 0..frames {
            assert_eq!(unsafe { luna_app_update(self.0) }, LUNA_OK);
        }
    }

    fn body(&self, desc: LunaPhysicsBodyDesc) -> u64 {
        let mut e = 0;
        assert_eq!(
            unsafe { luna_physics_create_body(self.0, &desc, &mut e) },
            LUNA_OK
        );
        e
    }

    fn ground(&self) -> u64 {
        self.body(LunaPhysicsBodyDesc {
            shape: LUNA_SHAPE_BOX,
            size: [20.0, 0.5, 20.0],
            motion_type: LUNA_MOTION_STATIC,
            position: [0.0, -0.5, 0.0],
            ..Default::default()
        })
    }

    fn ball(&self, position: [f32; 3]) -> LunaPhysicsBodyDesc {
        LunaPhysicsBodyDesc {
            shape: LUNA_SHAPE_SPHERE,
            size: [0.5, 0.0, 0.0],
            motion_type: LUNA_MOTION_DYNAMIC,
            position,
            ..Default::default()
        }
    }

    fn position(&self, e: u64) -> [f32; 3] {
        let mut info = LunaPhysicsBodyInfo::default();
        assert_eq!(
            unsafe { luna_physics_get_body(self.0, e, &mut info) },
            LUNA_OK
        );
        info.position
    }

    fn create(
        &self,
        f: unsafe extern "C" fn(
            *mut LunaApp,
            *const std::ffi::c_char,
            usize,
            *mut u64,
        ) -> LunaStatus,
        json: &str,
    ) -> u64 {
        let mut e = 0;
        let status = unsafe { f(self.0, json.as_ptr().cast(), json.len(), &mut e) };
        assert_eq!(status, LUNA_OK, "{}", last_error());
        e
    }

    fn json(
        &self,
        f: unsafe extern "C" fn(*mut LunaApp, u64, *mut LunaBuf) -> LunaStatus,
        e: u64,
    ) -> Value {
        let mut buf = LunaBuf::default();
        assert_eq!(
            unsafe { f(self.0, e, &mut buf) },
            LUNA_OK,
            "{}",
            last_error()
        );
        take(buf)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

fn take(mut buf: LunaBuf) -> Value {
    let s = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) };
    let v = serde_json::from_slice(s).unwrap();
    unsafe { luna_buf_free(&mut buf) };
    v
}

fn last_error() -> String {
    let mut buf = LunaBuf::default();
    unsafe { luna_last_error(&mut buf) };
    let s = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) })
        .into_owned();
    unsafe { luna_buf_free(&mut buf) };
    s
}

#[test]
fn c_spawns_a_point_joint_from_component_bytes() {
    let app = App::with_physics();
    let ball = app.body(app.ball([1.0, 3.0, 0.0]));
    let id = |name: &str| {
        let mut id = 0;
        assert_eq!(
            unsafe { luna_component_id(app.0, name.as_ptr().cast(), name.len(), &mut id) },
            LUNA_OK
        );
        id
    };
    let ids = [
        id("luna-physics-module::PhysicsJoint"),
        id("luna-physics-module::PointJoint"),
    ];
    // PhysicsJoint { body1: none, body2, space, priority, two step overrides, enabled }, padded
    // to 40 bytes; PointJoint { point1, point2 }.
    let mut data = Vec::new();
    data.extend(0u64.to_le_bytes());
    data.extend(ball.to_le_bytes());
    data.extend([0u8; 16]);
    data.extend([1u8, 0, 0, 0, 0, 0, 0, 0]);
    for v in [1.0f32, 3.0, 0.0, 1.0, 3.0, 0.0] {
        data.extend(v.to_le_bytes());
    }
    let mut joint = 0;
    let status = unsafe {
        luna_entity_spawn(
            app.0,
            ids.as_ptr(),
            ids.len(),
            data.as_ptr(),
            data.len(),
            &mut joint,
        )
    };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    app.update(30);
    let p = app.position(ball);
    assert!(
        (p[1] - 3.0).abs() < 0.01,
        "the point joint holds the ball: {p:?}"
    );
    let info = app.json(luna_physics_constraint_get, joint);
    assert_eq!(info["status"], "live", "{info}");
}

#[test]
fn a_hinge_made_from_c_swings_a_ball_and_reports_its_impulse() {
    let app = App::with_physics();
    let ball = app.body(app.ball([1.0, 3.0, 0.0]));
    let kind = "hinge";
    let settings = r#"{"point1": [0.0, 3.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]}"#;
    let mut hinge = 0;
    let status = unsafe {
        luna_physics_constraint_create(
            app.0,
            kind.as_ptr().cast(),
            kind.len(),
            0,
            ball,
            settings.as_ptr().cast(),
            settings.len(),
            &mut hinge,
        )
    };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    app.update(30);
    let p = app.position(ball);
    let r = (p[0].powi(2) + (p[1] - 3.0).powi(2)).sqrt();
    assert!((r - 1.0).abs() < 0.02 && p[1] < 2.5, "{p:?}");
    let info = app.json(luna_physics_constraint_get, hinge);
    assert_eq!(info["type"], "hinge", "{info}");
    let list = {
        let mut buf = LunaBuf::default();
        assert_eq!(
            unsafe { luna_physics_constraint_list(app.0, &mut buf) },
            LUNA_OK
        );
        take(buf)
    };
    assert_eq!(list["constraints"].as_array().unwrap().len(), 1, "{list}");
    let motor = r#"{"state": "velocity", "target_angular_velocity": 2.0}"#;
    let status = unsafe {
        luna_physics_constraint_set_motor(app.0, hinge, motor.as_ptr().cast(), motor.len())
    };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    assert_eq!(
        unsafe { luna_physics_constraint_set_enabled(app.0, hinge, 0) },
        LUNA_OK
    );
    app.update(60);
    assert!(app.position(ball)[1] < 1.0, "a disabled hinge lets go");
    assert_eq!(unsafe { luna_physics_remove(app.0, hinge) }, LUNA_OK);
    assert_eq!(
        unsafe { luna_physics_remove(app.0, hinge) },
        LUNA_ERR_NOT_FOUND
    );
}

#[test]
fn a_character_moved_from_c_walks_and_reports_standing_on_the_ground() {
    let app = App::with_physics();
    let ground = app.ground();
    let c = app.create(
        luna_physics_character_create,
        r#"{"position": [0.0, 0.9, 0.0]}"#,
    );
    let v = [2.0f32, 0.0, 0.0];
    assert_eq!(
        unsafe { luna_physics_character_move(app.0, c, v.as_ptr(), 0.0) },
        LUNA_OK
    );
    app.update(60);
    let mut s = LunaPhysicsCharacterState::default();
    assert_eq!(
        unsafe { luna_physics_character_state(app.0, c, &mut s) },
        LUNA_OK
    );
    assert_eq!(s.ground_state, 0);
    assert_eq!(s.ground_entity, ground);
    assert!(s.position[0] > 1.5, "{:?}", s.position);
    assert_eq!(
        unsafe { luna_physics_character_state(app.0, ground, &mut s) },
        LUNA_ERR_NOT_FOUND
    );
}

#[test]
fn c_spawns_a_character_from_components_and_it_lands() {
    let app = App::with_physics();
    let ground = app.ground();
    let id = |name: &str| {
        let mut id = 0;
        assert_eq!(
            unsafe { luna_component_id(app.0, name.as_ptr().cast(), name.len(), &mut id) },
            LUNA_OK
        );
        id
    };
    // A capsule body far below the floor lends the character its shape entity: the first field
    // of its `RigidBody`.
    let holder = app.body(LunaPhysicsBodyDesc {
        shape: LUNA_SHAPE_CAPSULE,
        size: [0.5, 0.3, 0.0],
        motion_type: LUNA_MOTION_STATIC,
        position: [0.0, -50.0, 0.0],
        ..Default::default()
    });
    let (mut p, mut len) = (ptr::null(), 0);
    let rigid_body = id("luna-physics-module::RigidBody");
    assert_eq!(
        unsafe { luna_entity_get(app.0, holder, rigid_body, &mut p, &mut len) },
        LUNA_OK
    );
    let shape = u64::from_le_bytes(
        unsafe { std::slice::from_raw_parts(p, 8) }
            .try_into()
            .unwrap(),
    );
    // Transform { translation, rotation, scale }.
    let mut transform = Vec::new();
    for v in [0.0f32, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0] {
        transform.extend(v.to_le_bytes());
    }
    let ids = [id("luna-scene::Transform")];
    let mut c = 0;
    let status = unsafe {
        luna_entity_spawn(
            app.0,
            ids.as_ptr(),
            1,
            transform.as_ptr(),
            transform.len(),
            &mut c,
        )
    };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    let character = format!(
        r#"{{"kind": 0, "shape": {shape}, "layer": 1, "max_slope_angle": 0.87, "mass": 70.0,
            "max_strength": 100.0, "inner_body": true, "step_up": 0.4, "stick_to_floor": 0.5}}"#
    );
    let status = unsafe {
        luna_entity_set_json(
            app.0,
            c,
            id("luna-physics-module::Character"),
            character.as_ptr().cast(),
            character.len(),
        )
    };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    app.update(60);
    let mut s = LunaPhysicsCharacterState::default();
    assert_eq!(
        unsafe { luna_physics_character_state(app.0, c, &mut s) },
        LUNA_OK
    );
    assert_eq!(s.ground_state, 0, "{s:?}");
    assert_eq!(s.ground_entity, ground);
    assert!((s.position[1] - 0.8).abs() < 0.05, "{s:?}");
}

#[test]
fn a_car_driven_from_c_speeds_up() {
    let app = App::with_physics();
    app.ground();
    let car = app.create(
        luna_physics_vehicle_create,
        r#"{"kind": "car", "position": [0.0, 1.0, 0.0]}"#,
    );
    assert_eq!(
        unsafe { luna_physics_vehicle_drive(app.0, car, 1.0, 0.0, 0.0, 0.0) },
        LUNA_OK
    );
    app.update(120);
    let mut s = LunaPhysicsVehicleState::default();
    assert_eq!(
        unsafe { luna_physics_vehicle_state(app.0, car, &mut s) },
        LUNA_OK
    );
    assert!(
        s.speed > 2.0 && s.gear >= 1 && s.wheels_in_contact == 4,
        "{s:?}"
    );
}

#[test]
fn a_cloth_from_c_hangs_from_its_pins_and_falls_when_unpinned() {
    let app = App::with_physics();
    app.ground();
    let cloth = app.create(
        luna_physics_soft_create,
        r#"{"preset": "cloth", "size_x": 6, "spacing": 0.2, "position": [0.0, 2.0, 0.0]}"#,
    );
    app.update(30);
    let mut n = 0usize;
    let status = unsafe { luna_physics_soft_vertices(app.0, cloth, ptr::null_mut(), 0, &mut n) };
    assert_eq!(status, LUNA_OK);
    assert_eq!(n, 36);
    let mut xyz = vec![0.0f32; 3 * n];
    let status = unsafe { luna_physics_soft_vertices(app.0, cloth, xyz.as_mut_ptr(), n, &mut n) };
    assert_eq!(status, LUNA_OK);
    assert!(
        (xyz[1] - 2.0).abs() < 1.0e-3,
        "a pinned corner moved: {}",
        xyz[1]
    );
    let corners = [0u32, 5, 30, 35];
    let mut pinned = 9;
    let status =
        unsafe { luna_physics_soft_pin(app.0, cloth, corners.as_ptr(), 4, 0, &mut pinned) };
    assert_eq!(status, LUNA_OK);
    assert_eq!(pinned, 0);
    app.update(120);
    let info = app.json(luna_physics_soft_get, cloth);
    assert!(info["lowest"].as_f64().unwrap() < 0.2, "{info}");
}

#[test]
fn a_ragdoll_from_c_can_be_posed_and_read() {
    let app = App::with_physics();
    app.ground();
    let doll = app.create(
        luna_physics_ragdoll_create,
        r#"{"position": [0.0, 0.0, 0.0]}"#,
    );
    let pose = r#"{"mode": "kinematic"}"#;
    let status =
        unsafe { luna_physics_ragdoll_set_pose(app.0, doll, pose.as_ptr().cast(), pose.len()) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    assert_eq!(
        unsafe { luna_physics_ragdoll_activate(app.0, doll) },
        LUNA_OK
    );
    app.update(30);
    let info = app.json(luna_physics_ragdoll_get, doll);
    assert_eq!(info["drive"], "kinematic");
    assert_eq!(info["parts"].as_array().unwrap().len(), 12);
    assert_eq!(unsafe { luna_physics_remove(app.0, doll) }, LUNA_OK);
}

#[test]
fn c_spawns_a_soft_body_and_a_ragdoll_from_components_and_blobs() {
    use luna_physics_module::luna_physics::soft_body::SoftBodySharedSettings;
    let app = App::with_physics();
    app.ground();
    let id = |name: &str| {
        let mut id = 0;
        assert_eq!(
            unsafe { luna_component_id(app.0, name.as_ptr().cast(), name.len(), &mut id) },
            LUNA_OK
        );
        id
    };
    let transform = id("luna-scene::Transform");
    // A root entity at `at` holding only a `Transform`.
    let spawn = |at: [f32; 3]| {
        let mut bytes = Vec::new();
        for v in at.into_iter().chain([0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]) {
            bytes.extend(v.to_le_bytes());
        }
        let mut e = 0;
        let status =
            unsafe { luna_entity_spawn(app.0, &transform, 1, bytes.as_ptr(), bytes.len(), &mut e) };
        assert_eq!(status, LUNA_OK, "{}", last_error());
        e
    };
    let set = |e: u64, component: &str, json: &str| {
        let status = unsafe {
            luna_entity_set_json(app.0, e, id(component), json.as_ptr().cast(), json.len())
        };
        assert_eq!(status, LUNA_OK, "{}", last_error());
    };
    // A soft cube: its settings on an entity of their own, then the soft body naming them.
    let settings = spawn([0.0; 3]);
    let name = "luna-physics-module::soft_settings";
    let mut blob = 0;
    assert_eq!(
        unsafe { luna_blob_register(app.0, name.as_ptr().cast(), name.len(), &mut blob) },
        LUNA_OK
    );
    let bytes = SoftBodySharedSettings::create_cube(3, 0.2).save_binary_state();
    assert_eq!(
        unsafe { luna_blob_set(app.0, settings, blob, bytes.as_ptr(), bytes.len()) },
        LUNA_OK
    );
    let cube = spawn([0.0, 1.0, 0.0]);
    set(
        cube,
        "luna-physics-module::SoftBody",
        &format!(
            r#"{{"settings": {settings}, "layer": 1, "iterations": 5, "friction": 0.2,
                "linear_damping": 0.1, "gravity_factor": 1.0, "allow_sleeping": true}}"#
        ),
    );
    // A human sharing the settings of one made by luna_physics_ragdoll_create: a root naming
    // them and a part child per joint.
    let made = app.create(
        luna_physics_ragdoll_create,
        r#"{"position": [0.0, 0.0, -4.0]}"#,
    );
    let mut buf = LunaBuf::default();
    assert_eq!(
        unsafe { luna_entity_get_json(app.0, made, id("luna-physics-module::Ragdoll"), &mut buf) },
        LUNA_OK
    );
    let shared = take(buf)["settings"].as_u64().unwrap();
    let root = spawn([3.0, 0.0, 0.0]);
    set(
        root,
        "luna-physics-module::Ragdoll",
        &format!(r#"{{"settings": {shared}}}"#),
    );
    let parts: Vec<u64> = (0..12)
        .map(|joint| {
            let p = spawn([0.0; 3]);
            set(
                p,
                "luna-physics-module::RagdollPart",
                &format!(r#"{{"joint": {joint}}}"#),
            );
            assert_eq!(unsafe { luna_entity_attach(app.0, p, root, 0) }, LUNA_OK);
            p
        })
        .collect();
    app.update(120);
    let soft = app.json(luna_physics_soft_get, cube);
    let lowest = soft["lowest"].as_f64().unwrap();
    assert!(lowest > -0.05 && lowest < 0.1, "{soft}");
    let doll = app.json(luna_physics_ragdoll_get, root);
    for (j, p) in parts.iter().enumerate() {
        assert_eq!(doll["parts"][j]["entity"], *p, "{doll}");
    }
}

#[test]
fn layers_and_group_filters_set_from_c_change_what_collides() {
    let app = App::with_physics();
    app.ground();
    let layers = r#"{"layers": [{"broad_phase": 0, "static_only": true}, {"broad_phase": 1}, {"broad_phase": 1}], "enable": [2, 2]}"#;
    let status = unsafe { luna_physics_set_layers(app.0, layers.as_ptr().cast(), layers.len()) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    let ghost = app.body(LunaPhysicsBodyDesc {
        layer: 3,
        ..app.ball([0.0, 1.0, 0.0])
    });
    let pairs = [0u32, 1];
    let mut filter = 99;
    let status = unsafe { luna_physics_add_group_filter(app.0, 2, pairs.as_ptr(), 1, &mut filter) };
    assert_eq!(status, LUNA_OK);
    let grouped = |sub, y| {
        app.body(LunaPhysicsBodyDesc {
            group_filter: filter + 1,
            group_id: 1,
            sub_group_id: sub,
            allowed_dofs: 0b000_010,
            ..app.ball([3.0, y, 0.0])
        })
    };
    let low = grouped(0, 0.5);
    let high = grouped(1, 2.0);
    app.update(60);
    assert!(app.position(ghost)[1] < -1.0, "layer 2 hit the ground");
    assert!((app.position(low)[1] - 0.5).abs() < 0.05);
    assert!(
        (app.position(high)[1] - 0.5).abs() < 0.05,
        "sub groups 0 and 1 collided"
    );
    let mut buf = LunaBuf::default();
    assert_eq!(unsafe { luna_physics_get_layers(app.0, &mut buf) }, LUNA_OK);
    assert_eq!(take(buf)["layers"].as_array().unwrap().len(), 3);
}

/// Held by each test that adds the hair module (which takes the first GPU): GPU devices created
/// and dropped on parallel threads crash the Vulkan loader.
fn one_gpu_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn hair_from_c_hangs_on_its_head_on_a_gpu_or_says_why_not() {
    let _gpu = one_gpu_at_a_time();
    let app = App::with_physics();
    assert_eq!(
        unsafe { luna_physics_hair_add_module(app.0) },
        LUNA_OK,
        "{}",
        last_error()
    );
    let head = app.create(
        luna_physics_hair_create,
        r#"{"strands": 8, "position": [0.0, 1.0, 0.0]}"#,
    );
    app.update(60);
    let mut info = app.json(luna_physics_hair_get, head);
    assert_eq!(info["strands"], 8);
    if info["simulated"] == true {
        // Asking starts reading the positions back; they arrive frames later.
        for _ in 0..30 {
            app.update(1);
            info = app.json(luna_physics_hair_get, head);
            if info.get("lowest_tip").is_some() {
                break;
            }
        }
        assert!(info["lowest_tip"].as_f64().unwrap() < 1.0, "{info}");
    } else {
        assert!(
            info["reason"].as_str().unwrap().contains("null backend"),
            "{info}"
        );
    }
}

/// The bytes `luna_physics_save_state` gives.
fn saved(app: &App) -> Vec<u8> {
    let mut buf = LunaBuf::default();
    let status = unsafe { luna_physics_save_state(app.0, &mut buf) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    let bytes = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) }.to_vec();
    unsafe { luna_buf_free(&mut buf) };
    bytes
}

#[test]
fn a_state_saved_from_c_holds_the_hair_and_restoring_it_continues_the_hair_exactly() {
    let _gpu = one_gpu_at_a_time();
    let app = App::with_physics();
    assert_eq!(unsafe { luna_physics_hair_add_module(app.0) }, LUNA_OK);
    let head = app.create(
        luna_physics_hair_create,
        r#"{"strands": 8, "position": [0.0, 1.0, 0.0]}"#,
    );
    app.update(20);
    if app.json(luna_physics_hair_get, head)["simulated"] != true {
        println!("skipping: hair is not simulated without a GPU");
        return;
    }
    // Only the hair moves (its head is kinematic and still), so the bytes change with it.
    let start = saved(&app);
    app.update(10);
    let ahead = saved(&app);
    assert_ne!(start, ahead);
    let status = unsafe { luna_physics_restore_state(app.0, start.as_ptr(), start.len()) };
    assert_eq!(status, LUNA_OK, "{}", last_error());
    app.update(10);
    assert_eq!(saved(&app), ahead);
    assert_eq!(app.json(luna_physics_hair_get, head)["frames"], 30);
    // Cut off hair bytes are refused.
    let cut = unsafe { luna_physics_restore_state(app.0, start.as_ptr(), start.len() - 1) };
    assert_eq!(cut, LUNA_ERR_INVALID);
}
