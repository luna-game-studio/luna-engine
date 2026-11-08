use luna_ecs::{Component, ComponentDesc, EcsError, FieldDesc, ScalarKind, World, component};

component! {
    pub struct Health { pub current: f32, pub max: f32, pub flags: [u8; 4] }
}

#[test]
fn component_macro_describes_the_layout() {
    let d = Health::descriptor();
    assert_eq!(d.name, "luna-ecs::Health");
    assert_eq!((d.size, d.align), (12, 4));
    assert_eq!(
        d.fields,
        vec![
            FieldDesc {
                name: "current".into(),
                offset: 0,
                kind: ScalarKind::F32,
                count: 1
            },
            FieldDesc {
                name: "max".into(),
                offset: 4,
                kind: ScalarKind::F32,
                count: 1
            },
            FieldDesc {
                name: "flags".into(),
                offset: 8,
                kind: ScalarKind::U8,
                count: 4
            },
        ]
    );
}

#[test]
fn registering_the_same_layout_twice_returns_the_same_id() {
    let mut world = World::new();
    let a = world
        .register_dynamic(ComponentDesc::opaque("script::Tag", 8, 4))
        .unwrap();
    let b = world
        .register_dynamic(ComponentDesc::opaque("script::Tag", 8, 4))
        .unwrap();
    assert_eq!(a, b);
    assert_eq!(world.component_id_by_name("script::Tag"), Some(a));
}

#[test]
fn registering_a_name_with_a_different_layout_fails() {
    let mut world = World::new();
    world
        .register_dynamic(ComponentDesc::opaque("script::Tag", 8, 4))
        .unwrap();
    assert_eq!(
        world.register_dynamic(ComponentDesc::opaque("script::Tag", 16, 4)),
        Err(EcsError::LayoutMismatch("script::Tag".into()))
    );
}

#[test]
fn invalid_descriptors_are_rejected() {
    let mut world = World::new();
    for bad in [
        ComponentDesc::opaque("", 4, 4),
        ComponentDesc::opaque("a", 4, 3),
        ComponentDesc::opaque("b", 64, 32),
        ComponentDesc::opaque("c", 6, 4),
        ComponentDesc {
            name: "d".into(),
            size: 4,
            align: 4,
            fields: vec![FieldDesc {
                name: "x".into(),
                offset: 2,
                kind: ScalarKind::F32,
                count: 1,
            }],
        },
    ] {
        assert!(matches!(
            world.register_dynamic(bad),
            Err(EcsError::InvalidDescriptor(_))
        ));
    }
}

#[test]
fn a_typed_component_and_a_dynamic_one_with_the_same_name_share_storage() {
    let mut world = World::new();
    let id = world.register_dynamic(Health::descriptor()).unwrap();
    let e = world.spawn((Health {
        current: 5.0,
        max: 10.0,
        flags: [1, 2, 3, 4],
    },));
    assert_eq!(world.register::<Health>(), id);
    let p = world.get_raw(e, id).unwrap();
    let bytes = unsafe { std::slice::from_raw_parts(p, 12) };
    assert_eq!(&bytes[0..4], &5.0f32.to_ne_bytes());
    assert_eq!(&bytes[8..12], &[1, 2, 3, 4]);
}

#[test]
fn raw_spawn_and_insert_check_sizes() {
    let mut world = World::new();
    let id = world
        .register_dynamic(ComponentDesc::opaque("script::Score", 4, 4))
        .unwrap();
    let e = world.spawn_raw(&[(id, &7u32.to_ne_bytes())]).unwrap();
    assert_eq!(unsafe { *(world.get_raw(e, id).unwrap() as *const u32) }, 7);
    assert!(matches!(
        world.insert_raw(e, &[(id, &[1, 2])]),
        Err(EcsError::SizeMismatch {
            expected: 4,
            got: 2,
            ..
        })
    ));
    assert_eq!(world.insert_raw(e, &[(id, &9u32.to_ne_bytes())]), Ok(true));
    assert_eq!(unsafe { *(world.get_raw(e, id).unwrap() as *const u32) }, 9);
    assert!(world.remove_raw(e, id));
    assert!(!world.has(e, id));
}

#[test]
fn zero_sized_components_work_as_tags() {
    let mut world = World::new();
    let tag = world
        .register_dynamic(ComponentDesc::opaque("script::Enemy", 0, 1))
        .unwrap();
    let e = world.spawn_raw(&[(tag, &[])]).unwrap();
    assert!(world.has(e, tag));
}

component! {
    pub struct Link { pub target: Option<luna_ecs::Entity>, pub targets: [Option<luna_ecs::Entity>; 2] }
}

#[test]
fn an_optional_entity_field_is_an_entity_field_where_zero_is_none() {
    let d = Link::descriptor();
    assert_eq!(
        (d.fields[0].kind, d.fields[0].count),
        (ScalarKind::Entity, 1)
    );
    assert_eq!(
        (d.fields[1].kind, d.fields[1].count),
        (ScalarKind::Entity, 2)
    );
    let mut world = World::new();
    let id = world.register::<Link>();
    let e = world.spawn_raw(&[(id, &[0u8; 24])]).unwrap();
    assert_eq!(world.get::<Link>(e).unwrap().targets, [None, None]);
}
