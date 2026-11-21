use luna_ecs::{
    ChannelDesc, Component, ComponentDesc, EcsError, Entity, EventCursor, FieldDesc, Registry,
    ScalarKind, component,
};

component! {
    pub struct Pos { #[unit(m)] pub x: f32, pub y: f32 }
}

component! {
    pub struct Target { pub entity: Option<Entity> }
}

component! {
    /// Three bytes of padding after `on`.
    pub struct Flags { pub on: bool, #[values(one = 1, two = 2)] pub n: u32 }
}

component! {
    pub struct Cache { pub hits: u32 }
    flags: TRANSIENT
}

/// A Registry with components, a transient cache, a tree, symbols, a singleton, blobs and freed ids.
fn sample() -> (Registry, [Entity; 3]) {
    let mut w = Registry::new();
    w.intern("status.burning");
    let core = w.singleton("game.rules");
    w.insert(core, (Pos { x: 9.0, y: 9.0 },));
    let gone = w.spawn((Pos { x: 0.0, y: 0.0 },));
    let a = w.spawn((Pos { x: 1.0, y: 2.0 }, Cache { hits: 3 }));
    let b = w.spawn((
        Pos { x: 3.0, y: 4.0 },
        Target { entity: Some(a) },
        Flags { on: true, n: 2 },
    ));
    let c = w.spawn_empty();
    w.despawn(gone);
    w.attach(c, a, None).unwrap();
    let label = w.register_blob("game::label");
    w.set_blob(b, label, &b"bee"[..]);
    (w, [a, b, c])
}

#[test]
fn a_snapshot_restored_into_a_new_registry_saves_the_same_bytes_and_keeps_ids() {
    let (mut w, [a, b, c]) = sample();
    let bytes = w.snapshot(false);

    let mut restored = Registry::new();
    restored.restore(&bytes).unwrap();
    assert_eq!(restored.snapshot(false), bytes);

    assert_eq!(restored.get::<Pos>(a), Some(&Pos { x: 1.0, y: 2.0 }));
    assert_eq!(restored.get::<Target>(b).unwrap().entity, Some(a));
    assert_eq!(restored.get::<Flags>(b), Some(&Flags { on: true, n: 2 }));
    for (name, desc) in [
        (Pos::NAME, Pos::descriptor()),
        (Flags::NAME, Flags::descriptor()),
    ] {
        let id = restored.component_id_by_name(name).unwrap();
        assert_eq!(
            restored.component_desc(id),
            Some(&desc),
            "field hints are saved"
        );
    }
    assert_eq!(
        restored.get::<Cache>(a),
        None,
        "transient components are not saved"
    );
    assert_eq!(restored.parent(c), Some(a));
    let label = restored.blob_id("game::label").unwrap();
    assert_eq!(restored.blob(b, label), Some(&b"bee"[..]));
    assert_eq!(
        restored.find_singleton("game.rules"),
        w.find_singleton("game.rules")
    );
    let names = |w: &Registry| {
        w.symbols()
            .map(|(s, n)| (s, n.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&restored), names(&w));
    assert_eq!(
        restored.spawn_empty(),
        w.spawn_empty(),
        "the free list is restored"
    );
}

#[test]
fn restoring_into_the_same_registry_rolls_back_rows_ids_and_change_logs() {
    let (mut w, [a, b, _]) = sample();
    let pos = w.component_id::<Pos>().unwrap();
    let bytes = w.snapshot(false);
    let mut cursor = w.track_changes(pos);

    w.get_mut::<Pos>(a).unwrap().x = 100.0;
    w.despawn(b);
    let late = w.spawn((Pos { x: 7.0, y: 7.0 },));
    w.restore(&bytes).unwrap();

    assert_eq!(w.snapshot(false), bytes);
    assert_eq!(w.get::<Pos>(a).unwrap().x, 1.0);
    assert!(w.contains(b));
    assert!(!w.contains(late), "entities spawned later are gone");
    assert!(
        w.read_changes(&mut cursor).is_none(),
        "readers must look again"
    );
    assert!(w.read_changes(&mut cursor).is_some());
}

#[test]
fn a_remapped_load_gives_new_ids_and_rewrites_entity_fields() {
    let (w, [a, b, c]) = sample();
    let bytes = w.snapshot(false);

    let mut other = Registry::new();
    let rules = other.singleton("game.rules");
    let keep = other.spawn((Pos { x: -1.0, y: -1.0 },));
    let pairs = other.load_remapped(&bytes).unwrap();
    let new = |e: Entity| pairs.iter().find(|p| p.0 == e).unwrap().1;

    assert_eq!(pairs.len(), 4, "every saved entity is loaded once");
    assert_eq!(other.get::<Pos>(keep).unwrap().x, -1.0);
    assert_eq!(other.get::<Target>(new(b)).unwrap().entity, Some(new(a)));
    assert_eq!(other.parent(new(c)), Some(new(a)));
    assert_eq!(other.children(new(a)).collect::<Vec<_>>(), [new(c)]);
    assert_eq!(other.get::<Pos>(rules), Some(&Pos { x: 9.0, y: 9.0 }));
    assert_eq!(other.find_singleton("game.rules"), Some(rules));
    assert!(other.symbol("status.burning").is_some());
    let label = other.blob_id("game::label").unwrap();
    assert_eq!(other.blob(new(b), label), Some(&b"bee"[..]));
}

fn field(name: &str, offset: u32, kind: ScalarKind) -> FieldDesc {
    FieldDesc {
        name: name.into(),
        offset,
        kind,
        count: 1,
        hint: Default::default(),
    }
}

/// `{hp: u32, armor: u8, gone: bool}`, the layout saved first.
fn old_health() -> ComponentDesc {
    ComponentDesc {
        fields: vec![
            field("hp", 0, ScalarKind::U32),
            field("armor", 4, ScalarKind::U8),
            field("gone", 5, ScalarKind::Bool),
        ],
        ..ComponentDesc::opaque("game::Health", 8, 4)
    }
}

/// `{armor: i8, hp: f32, shield: u32 = 5}`: reordered, converted, one field dropped, one added.
fn new_health() -> ComponentDesc {
    let mut default = vec![0; 12];
    default[8..].copy_from_slice(&5u32.to_ne_bytes());
    ComponentDesc {
        fields: vec![
            field("armor", 0, ScalarKind::I8),
            field("hp", 4, ScalarKind::F32),
            field("shield", 8, ScalarKind::U32),
        ],
        default,
        ..ComponentDesc::opaque("game::Health", 12, 4)
    }
}

fn old_health_bytes() -> Vec<u8> {
    let mut v = 300u32.to_ne_bytes().to_vec();
    v.extend([200, 1, 0, 0]);
    v
}

fn read_new_health(w: &Registry, e: Entity) -> (i8, f32, u32) {
    let id = w.component_id_by_name("game::Health").unwrap();
    let p = w.get_raw(e, id).unwrap();
    // SAFETY: `game::Health` has the new layout: i8 at 0, f32 at 4, u32 at 8.
    unsafe {
        (
            (p as *const i8).read(),
            (p.add(4) as *const f32).read_unaligned(),
            (p.add(8) as *const u32).read_unaligned(),
        )
    }
}

#[test]
fn a_snapshot_with_an_older_layout_restores_by_field_name() {
    let mut old = Registry::new();
    let id = old.register_dynamic(old_health()).unwrap();
    let e = old.spawn_raw(&[(id, &old_health_bytes())]).unwrap();
    let bytes = old.snapshot(false);

    let mut w = Registry::new();
    w.register_dynamic(new_health()).unwrap();
    w.restore(&bytes).unwrap();
    assert_eq!(read_new_health(&w, e), (127, 300.0, 5));
}

#[test]
fn migrating_a_component_converts_every_row_by_field_name() {
    let mut w = Registry::new();
    let id = w.register_dynamic(old_health()).unwrap();
    let e = w.spawn_raw(&[(id, &old_health_bytes())]).unwrap();
    let mut cursor = w.track_changes(id);

    assert_eq!(w.migrate_component(new_health()), Ok(id));
    assert_eq!(read_new_health(&w, e), (127, 300.0, 5));
    assert_eq!(w.component_desc(id), Some(&new_health()));
    assert_eq!(w.read_changes(&mut cursor), Some(&[e][..]));
}

#[test]
fn a_component_registered_by_a_rust_type_cannot_change_layout() {
    let mut w = Registry::new();
    w.register::<Pos>();
    let wider = ComponentDesc::opaque(<Pos as Component>::NAME, 16, 4);
    assert_eq!(
        w.migrate_component(wider),
        Err(EcsError::LayoutMismatch(<Pos as Component>::NAME.into()))
    );
}

#[test]
fn bytes_that_are_not_a_valid_snapshot_are_refused_and_change_nothing() {
    let (mut w, [a, ..]) = sample();
    let bytes = w.snapshot(false);
    let longer = [bytes.as_slice(), &[0]].concat();
    for bad in [&b"nonsense"[..], &bytes[..bytes.len() - 1], &longer] {
        assert!(matches!(w.restore(bad), Err(EcsError::InvalidSnapshot(_))));
        assert!(matches!(
            w.load_remapped(bad),
            Err(EcsError::InvalidSnapshot(_))
        ));
    }
    assert_eq!(w.snapshot(false), bytes);
    assert!(w.contains(a));
}

#[test]
fn channels_are_saved_on_request_with_their_sequence_numbers() {
    let mut w = Registry::new();
    let record = ComponentDesc {
        fields: vec![field("who", 0, ScalarKind::Entity)],
        ..ComponentDesc::opaque("game::Hit", 8, 8)
    };
    let ch = w
        .register_channel(ChannelDesc {
            record,
            capacity: 2,
            payload_bytes: 64,
        })
        .unwrap();
    let e = w.spawn_empty();
    for p in [&b"one"[..], b"two", b"three"] {
        w.send_event(ch, &e.to_bits().to_ne_bytes(), p).unwrap();
    }
    let with = w.snapshot(true);
    assert_ne!(w.snapshot(false), with);

    let mut r = Registry::new();
    r.restore(&with).unwrap();
    assert_eq!(r.snapshot(true), with);
    let ch = r.channel_id("game::Hit").unwrap();
    let mut cursor = EventCursor {
        channel: ch,
        next: 0,
    };
    assert_eq!(r.read_events(&mut cursor).err().unwrap().lost, 1);
    let kept: Vec<_> = r
        .read_events(&mut cursor)
        .unwrap()
        .map(|ev| (ev.seq, ev.payload.to_vec()))
        .collect();
    assert_eq!(kept, [(1, b"two".to_vec()), (2, b"three".to_vec())]);
}

#[test]
fn a_saved_tree_loads_as_a_copy_with_references_inside_it_remapped() {
    let mut w = Registry::new();
    let top = w.spawn_empty();
    let outside = w.spawn((Pos { x: 0.0, y: 0.0 },));
    let root = w.spawn((Pos { x: 1.0, y: 0.0 },));
    let a = w.spawn((Target { entity: None },));
    let b = w.spawn((
        Target {
            entity: Some(outside),
        },
        Cache { hits: 1 },
    ));
    w.get_mut::<Target>(a).unwrap().entity = Some(b);
    w.attach(root, top, None).unwrap();
    w.attach(a, root, None).unwrap();
    w.attach(b, root, None).unwrap();
    let label = w.register_blob("game::label");
    w.set_blob(b, label, &b"bee"[..]);

    let bytes = w.snapshot_tree(root).unwrap();
    let pairs = w.load_remapped(&bytes).unwrap();
    assert_eq!(pairs.len(), 3, "only the tree is saved");
    let copy = pairs
        .iter()
        .map(|p| p.1)
        .find(|&e| w.parent(e).is_none())
        .unwrap();
    let kids: Vec<_> = w.children(copy).collect();
    assert_eq!(kids.len(), 2);
    assert!(!kids.contains(&a) && !kids.contains(&b));
    assert_eq!(w.get::<Pos>(copy).unwrap().x, 1.0);
    assert_eq!(w.get::<Target>(kids[0]).unwrap().entity, Some(kids[1]));
    assert_eq!(
        w.get::<Target>(kids[1]).unwrap().entity,
        None,
        "outside references are cleared"
    );
    assert_eq!(w.get::<Cache>(kids[1]), None);
    assert_eq!(w.blob(kids[1], label), Some(&b"bee"[..]));
    assert_eq!(w.parent(root), Some(top), "the original stays linked");

    let mut other = Registry::new();
    other.register::<Target>();
    let pairs = other.load_remapped(&bytes).unwrap();
    let copy = pairs
        .iter()
        .map(|p| p.1)
        .find(|&e| other.parent(e).is_none())
        .unwrap();
    assert_eq!(
        other.snapshot_tree(copy).unwrap(),
        bytes,
        "a tree saves the same bytes in any Registry"
    );
}

component! {
    pub struct Tags { #[symbol] pub name: u32, #[symbol] pub more: [u32; 2] }
}

#[test]
fn a_saved_tree_keeps_the_names_of_its_symbol_fields_in_another_registry() {
    let mut w = Registry::new();
    w.intern("unused");
    let name = w.intern("crate.lid").0;
    let hinge = w.intern("hinge").0;
    let root = w.spawn((Tags {
        name,
        more: [hinge, 9999],
    },));
    let bytes = w.snapshot_tree(root).unwrap();

    let mut other = Registry::new();
    other.intern("first");
    other.intern("hinge");
    let pairs = other.load_remapped(&bytes).unwrap();
    let tags = *other.get::<Tags>(pairs[0].1).unwrap();
    let names = [tags.name, tags.more[0]].map(|s| other.symbol_name(luna_ecs::Symbol(s)));
    assert_eq!(names, [Some("crate.lid"), Some("hinge")]);
    assert_eq!(
        tags.more[1],
        u32::MAX,
        "an id without a name loads as no symbol"
    );
    assert_eq!(
        other.snapshot_tree(pairs[0].1).unwrap(),
        w.snapshot_tree(root).unwrap(),
        "a tree saves the same bytes in any Registry"
    );

    let full = w.snapshot(false);
    let mut third = Registry::new();
    third.intern("first");
    let pairs = third.load_remapped(&full).unwrap();
    let (_, copy) = pairs.iter().find(|p| p.0 == root).unwrap();
    let name = third.get::<Tags>(*copy).unwrap().name;
    assert_eq!(third.symbol_name(luna_ecs::Symbol(name)), Some("crate.lid"));
}

#[test]
fn saving_the_tree_of_a_dead_entity_fails() {
    let mut w = Registry::new();
    let e = w.spawn_empty();
    w.despawn(e);
    assert_eq!(w.snapshot_tree(e), Err(EcsError::DeadEntity(e)));
}

#[test]
fn a_new_symbol_hint_keeps_values_from_older_tree_snapshots() {
    let mut old = Registry::new();
    let mut previous = Tags::descriptor();
    previous.fields[0].hint = Default::default();
    let tags_id = old.register_dynamic(previous).unwrap();
    let name = 77u32;
    let retained = old.intern("kit.part").0;
    let values = [name, retained, retained].map(u32::to_ne_bytes).concat();
    let entity = old.spawn_raw(&[(tags_id, &values)]).unwrap();
    let saved = old.snapshot_tree(entity).unwrap();

    let mut current = Registry::new();
    current.register::<Tags>();
    current.intern("some.other.name");
    let pairs = current.load_remapped(&saved).unwrap();
    let tags = current.get::<Tags>(pairs[0].1).unwrap();
    assert_eq!(tags.name, name);
    assert_eq!(
        current.symbol_name(luna_ecs::Symbol(tags.more[0])),
        Some("kit.part")
    );
}
