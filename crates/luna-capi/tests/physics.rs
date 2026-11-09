//! The `luna_physics_*` functions.

use std::ptr;

use luna_capi::*;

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

    fn create(&self, desc: LunaPhysicsBodyDesc) -> Result<u64, LunaStatus> {
        let mut e = 0;
        match unsafe { luna_physics_create_body(self.0, &desc, &mut e) } {
            LUNA_OK => Ok(e),
            status => Err(status),
        }
    }

    fn stats(&self) -> LunaPhysicsStats {
        let mut s = LunaPhysicsStats::default();
        assert_eq!(unsafe { luna_physics_stats(self.0, &mut s) }, LUNA_OK);
        s
    }

    fn ray_down(&self, x: f32, z: f32) -> LunaPhysicsRayHit {
        let mut hit = LunaPhysicsRayHit::default();
        let (origin, dir) = ([x, 50.0, z], [0.0, -1.0, 0.0]);
        let status =
            unsafe { luna_physics_raycast(self.0, origin.as_ptr(), dir.as_ptr(), 100.0, &mut hit) };
        assert_eq!(status, LUNA_OK);
        hit
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

fn body(shape: u32, size: [f32; 3], motion_type: u32, position: [f32; 3]) -> LunaPhysicsBodyDesc {
    LunaPhysicsBodyDesc {
        shape,
        size,
        motion_type,
        position,
        ..LunaPhysicsBodyDesc::default()
    }
}

fn ground(app: &App) -> u64 {
    let desc = body(
        LUNA_SHAPE_BOX,
        [10.0, 0.5, 10.0],
        LUNA_MOTION_STATIC,
        [0.0, -0.5, 0.0],
    );
    app.create(desc).unwrap()
}

#[test]
fn a_ball_created_from_c_falls_onto_the_ground_where_a_ray_finds_it() {
    let app = App::with_physics();
    let g = ground(&app);
    let ball = app
        .create(body(
            LUNA_SHAPE_SPHERE,
            [0.5, 0.0, 0.0],
            LUNA_MOTION_DYNAMIC,
            [2.0, 3.0, 0.0],
        ))
        .unwrap();
    let s = app.stats();
    assert_eq!((s.bodies, s.active_bodies), (2, 1));
    app.update(120);
    let hit = app.ray_down(2.0, 0.0);
    assert_eq!((hit.hit, hit.entity), (1, ball));
    assert!((hit.point[1] - 1.0).abs() < 0.05, "top of the resting ball");
    assert!((hit.normal[1] - 1.0).abs() < 1e-3);
    let floor = app.ray_down(-5.0, 0.0);
    assert_eq!(floor.entity, g);
    assert!((floor.distance - 50.0).abs() < 1e-3);
    assert!(app.stats().steps >= 120);
}

#[test]
fn removing_a_body_from_c_clears_the_ray_and_unknown_entities_are_not_found() {
    let app = App::with_physics();
    let g = ground(&app);
    assert_eq!(unsafe { luna_physics_remove_body(app.0, g) }, LUNA_OK);
    assert_eq!(app.ray_down(0.0, 0.0).hit, 0);
    assert_eq!(app.stats().bodies, 0);
    assert_eq!(
        unsafe { luna_physics_remove_body(app.0, g) },
        LUNA_ERR_NOT_FOUND
    );
}

#[test]
fn gravity_and_impulses_set_from_c_move_bodies() {
    let app = App::with_physics();
    assert_eq!(
        unsafe { luna_physics_set_gravity(app.0, 0.0, 0.0, 0.0) },
        LUNA_OK
    );
    let ball = app
        .create(body(
            LUNA_SHAPE_BOX,
            [0.5, 0.5, 0.5],
            LUNA_MOTION_DYNAMIC,
            [0.0, 0.0, 0.0],
        ))
        .unwrap();
    // A 1 m box of density 1000 weighs 1000 kg: 1000 N·s is 1 m/s.
    assert_eq!(
        unsafe { luna_physics_apply_impulse(app.0, ball, 0.0, 0.0, 1000.0) },
        LUNA_OK
    );
    app.update(60);
    let hit = app.ray_down(0.0, 0.975);
    assert_eq!(hit.entity, ball, "one damped second at 1 m/s along z");
    let wall = app
        .create(body(
            LUNA_SHAPE_BOX,
            [1.0; 3],
            LUNA_MOTION_STATIC,
            [5.0, 0.0, 0.0],
        ))
        .unwrap();
    let pushed = unsafe { luna_physics_apply_impulse(app.0, wall, 1.0, 0.0, 0.0) };
    assert_eq!(pushed, LUNA_ERR_INVALID, "static bodies take no impulse");
}

#[test]
fn bad_body_descriptions_are_rejected() {
    let app = App::with_physics();
    let bad = [
        body(9, [1.0; 3], LUNA_MOTION_DYNAMIC, [0.0; 3]),
        body(LUNA_SHAPE_SPHERE, [0.0; 3], LUNA_MOTION_DYNAMIC, [0.0; 3]),
        body(LUNA_SHAPE_BOX, [1.0; 3], 7, [0.0; 3]),
    ];
    for desc in bad {
        assert_eq!(app.create(desc), Err(LUNA_ERR_INVALID), "{desc:?}");
    }
    let mut e = 0;
    let null = unsafe { luna_physics_create_body(app.0, ptr::null(), &mut e) };
    assert_eq!(null, LUNA_ERR_INVALID);
    assert_eq!(app.stats().bodies, 0);
}

#[test]
fn physics_calls_fail_until_the_module_is_added() {
    let mut app = ptr::null_mut();
    assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
    let mut s = LunaPhysicsStats::default();
    assert_eq!(unsafe { luna_physics_stats(app, &mut s) }, LUNA_ERR_FAILED);
    assert_eq!(unsafe { luna_physics_add_module(app) }, LUNA_OK);
    assert_eq!(
        unsafe { luna_physics_add_module(app) },
        LUNA_OK,
        "twice is fine"
    );
    assert_eq!(unsafe { luna_physics_stats(app, &mut s) }, LUNA_OK);
    unsafe { luna_app_destroy(app) };
}

#[test]
fn a_shape_cast_from_c_reports_the_first_body_in_the_way() {
    let app = App::with_physics();
    let g = ground(&app);
    let mut cast = LunaPhysicsShapeCast {
        shape: LUNA_SHAPE_SPHERE,
        size: [0.5, 0.0, 0.0],
        position: [1.0, 5.0, 0.0],
        rotation: [0.0; 4],
        direction: [0.0, -10.0, 0.0],
    };
    let mut hit = LunaPhysicsShapeCastHit::default();
    assert_eq!(
        unsafe { luna_physics_shape_cast(app.0, &cast, &mut hit) },
        LUNA_OK
    );
    assert_eq!((hit.hit, hit.entity), (1, g));
    assert!((hit.fraction - 0.45).abs() < 1e-3, "{hit:?}");
    assert!(hit.point[1].abs() < 1e-3 && (hit.normal[1] - 1.0).abs() < 1e-3);
    cast.direction = [0.0, 10.0, 0.0];
    assert_eq!(
        unsafe { luna_physics_shape_cast(app.0, &cast, &mut hit) },
        LUNA_OK
    );
    assert_eq!(hit.hit, 0);
    cast.direction = [0.0; 3];
    assert_eq!(
        unsafe { luna_physics_shape_cast(app.0, &cast, &mut hit) },
        LUNA_ERR_INVALID
    );
    cast.shape = 9;
    cast.direction = [0.0, -1.0, 0.0];
    assert_eq!(
        unsafe { luna_physics_shape_cast(app.0, &cast, &mut hit) },
        LUNA_ERR_INVALID
    );
}

#[test]
fn get_body_from_c_reads_the_live_body() {
    let app = App::with_physics();
    let g = ground(&app);
    let ball = app
        .create(body(
            LUNA_SHAPE_SPHERE,
            [0.5, 0.0, 0.0],
            LUNA_MOTION_DYNAMIC,
            [0.0, 3.0, 0.0],
        ))
        .unwrap();
    app.update(10);
    let mut info = LunaPhysicsBodyInfo::default();
    assert_eq!(
        unsafe { luna_physics_get_body(app.0, ball, &mut info) },
        LUNA_OK
    );
    assert_eq!(info.motion_type, LUNA_MOTION_DYNAMIC);
    assert_eq!((info.active, info.layer, info.allowed_dofs), (1, 1, 63));
    assert!(
        info.position[1] < 3.0 && info.linear_velocity[1] < -1.0,
        "{info:?}"
    );
    // A 0.5 m sphere at 1000 kg/m³.
    assert!((info.mass - 523.6).abs() < 0.1, "{info:?}");
    assert_eq!(
        unsafe { luna_physics_get_body(app.0, g, &mut info) },
        LUNA_OK
    );
    assert_eq!((info.motion_type, info.mass), (LUNA_MOTION_STATIC, 0.0));
    assert_eq!(unsafe { luna_physics_remove_body(app.0, ball) }, LUNA_OK);
    assert_eq!(
        unsafe { luna_physics_get_body(app.0, ball, &mut info) },
        LUNA_ERR_NOT_FOUND
    );
}

#[test]
fn a_state_saved_from_c_rolls_the_simulation_back() {
    let app = App::with_physics();
    ground(&app);
    let ball = app
        .create(body(
            LUNA_SHAPE_SPHERE,
            [0.5, 0.0, 0.0],
            LUNA_MOTION_DYNAMIC,
            [0.0, 5.0, 0.0],
        ))
        .unwrap();
    app.update(5);
    let mut state = LunaBuf::default();
    assert_eq!(
        unsafe { luna_physics_save_state(app.0, &mut state) },
        LUNA_OK
    );
    assert!(state.len > 0);
    let height = || app.ray_down(0.0, 0.0).point[1];
    let at_save = height();
    app.update(30);
    assert!(height() < at_save - 0.5);
    let restored = unsafe { luna_physics_restore_state(app.0, state.ptr, state.len) };
    assert_eq!(restored, LUNA_OK);
    assert_eq!(height(), at_save);
    assert_eq!(app.ray_down(0.0, 0.0).entity, ball);
    let cut = unsafe { luna_physics_restore_state(app.0, state.ptr, 3) };
    assert_eq!(cut, LUNA_ERR_INVALID);
    assert_eq!(
        unsafe { luna_physics_restore_state(app.0, ptr::null(), 4) },
        LUNA_ERR_INVALID
    );
    unsafe { luna_buf_free(&mut state) };
}

#[test]
fn debug_draw_settings_set_from_c_land_on_the_physics_debug_settings_component() {
    let app = App::with_physics();
    let set = |json: &str| unsafe {
        luna_physics_set_debug_draw(app.0, json.as_ptr().cast(), json.len())
    };
    assert_eq!(
        set(r#"{"enabled": true, "contacts": true, "step_submerged_volumes": true}"#),
        LUNA_OK
    );
    assert_eq!(set(r#"{"enabled": false, "glow": true}"#), LUNA_ERR_INVALID);
    assert_eq!(set("not json"), LUNA_ERR_INVALID);
    let (name, component) = ("luna.physics", "luna-physics-module::PhysicsDebugSettings");
    let (mut physics, mut id) = (0, 0);
    let found =
        unsafe { luna_singleton_get(app.0, name.as_ptr().cast(), name.len(), &mut physics) };
    assert_eq!(found, LUNA_OK);
    let found =
        unsafe { luna_component_id(app.0, component.as_ptr().cast(), component.len(), &mut id) };
    assert_eq!(found, LUNA_OK);
    let mut out = LunaBuf::default();
    assert_eq!(
        unsafe { luna_entity_get_json(app.0, physics, id, &mut out) },
        LUNA_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(out.ptr, out.len) };
    let settings: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    unsafe { luna_buf_free(&mut out) };
    assert_eq!(settings["enabled"], true);
    assert_eq!(settings["contacts"], true);
    assert_eq!(settings["step_submerged_volumes"], true);
    assert_eq!(settings["broad_phase"], false);
}

/// The bytes of a component or blob behind a C pointer.
fn bytes(p: *const u8, len: usize) -> Vec<u8> {
    unsafe { std::slice::from_raw_parts(p, len) }.to_vec()
}

#[test]
fn c_makes_a_shape_entity_with_blob_set_and_a_body_takes_it() {
    let app = App::with_physics();
    let g = ground(&app);
    let ball = app
        .create(body(
            LUNA_SHAPE_SPHERE,
            [0.5, 0.0, 0.0],
            LUNA_MOTION_DYNAMIC,
            [50.0, 50.0, 0.0],
        ))
        .unwrap();
    let (mut rigid_body, mut blob) = (0, 0);
    let name = "luna-physics-module::RigidBody";
    assert_eq!(
        unsafe { luna_component_id(app.0, name.as_ptr().cast(), name.len(), &mut rigid_body) },
        LUNA_OK
    );
    let name = "luna-physics-module::shape";
    assert_eq!(
        unsafe { luna_blob_register(app.0, name.as_ptr().cast(), name.len(), &mut blob) },
        LUNA_OK
    );
    let get = |e: u64| {
        let (mut p, mut len) = (ptr::null(), 0);
        assert_eq!(
            unsafe { luna_entity_get(app.0, e, rigid_body, &mut p, &mut len) },
            LUNA_OK
        );
        bytes(p, len)
    };
    // `RigidBody::shape` is its first field: the ground's shape entity.
    let ground_shape = u64::from_le_bytes(get(g)[..8].try_into().unwrap());
    let (mut p, mut len) = (ptr::null(), 0);
    assert_eq!(
        unsafe { luna_blob_get(app.0, ground_shape, blob, &mut p, &mut len) },
        LUNA_OK
    );
    let slab = bytes(p, len);
    let mut shape = 0;
    assert_eq!(
        unsafe { luna_entity_spawn(app.0, ptr::null(), 0, ptr::null(), 0, &mut shape) },
        LUNA_OK
    );
    assert_eq!(
        unsafe { luna_blob_set(app.0, shape, blob, slab.as_ptr(), slab.len()) },
        LUNA_OK
    );
    let mut rb = get(ball);
    rb[..8].copy_from_slice(&shape.to_le_bytes());
    assert_eq!(
        unsafe { luna_entity_insert(app.0, ball, rigid_body, rb.as_ptr(), rb.len()) },
        LUNA_OK
    );
    app.update(1);
    let mut info = LunaPhysicsBodyInfo::default();
    assert_eq!(
        unsafe { luna_physics_get_body(app.0, ball, &mut info) },
        LUNA_OK
    );
    let width = info.bounds_max[0] - info.bounds_min[0];
    assert!(
        (width - 20.0).abs() < 0.1,
        "the ball is a 20 m slab now: {info:?}"
    );
}
