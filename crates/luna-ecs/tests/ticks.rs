use luna_ecs::{
    Access, ChangeCursor, ChangeKind, ComponentDesc, Entity, QueryDesc, Registry, Schedule, Stage,
    component,
};

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Vel { pub x: f32 } }

fn n(full: usize) -> usize {
    if cfg!(miri) { full / 100 } else { full }
}

fn logged(registry: &Registry, cursor: &mut ChangeCursor) -> Vec<Entity> {
    registry
        .read_changes(cursor)
        .expect("the log reaches back")
        .to_vec()
}

#[test]
fn a_writing_pass_marks_and_logs_only_the_rows_it_writes() {
    let mut registry = Registry::new();
    let pos = registry.register::<Pos>();
    let es: Vec<Entity> = (0..600)
        .map(|i| registry.spawn((Pos { x: i as f32 }, Vel { x: 1.0 })))
        .collect();
    let before: Vec<u32> = es
        .iter()
        .map(|&e| registry.changed_tick(e, pos).unwrap())
        .collect();
    let mut cursor = registry.track_changes(pos);

    let mut q = registry.query::<(&mut Pos, &Vel)>();
    let mut sum = 0.0;
    q.for_each(&mut registry, |(p, v)| sum += p.x + v.x);
    assert_eq!(logged(&registry, &mut cursor), vec![], "nothing written");
    let after: Vec<u32> = es
        .iter()
        .map(|&e| registry.changed_tick(e, pos).unwrap())
        .collect();
    assert_eq!(after, before, "nothing stamped");

    q.par_for_each(&mut registry, |(mut p, _)| {
        if p.x as usize % 100 == 7 {
            p.x += 1.0;
            p.x += 1.0;
        }
    });
    let mut written = logged(&registry, &mut cursor);
    written.sort();
    let expected: Vec<Entity> = es.iter().copied().skip(7).step_by(100).collect();
    assert_eq!(written, expected, "each written row once");
    assert_ne!(registry.changed_tick(es[7], pos), Some(before[7]));
    assert_eq!(registry.changed_tick(es[8], pos), Some(before[8]));
}

#[test]
fn a_write_marked_term_stamps_only_the_rows_the_callback_marks() {
    let mut registry = Registry::new();
    let score = registry
        .register_dynamic(ComponentDesc::opaque("script::Score", 4, 4))
        .unwrap();
    let es: Vec<Entity> = (0..10u32)
        .map(|i| registry.spawn_raw(&[(score, &i.to_ne_bytes())]).unwrap())
        .collect();
    let mut cursor = registry.track_changes(score);
    let mut q = registry
        .query_dynamic(QueryDesc {
            terms: vec![Access::WriteMarked(score)],
            ..Default::default()
        })
        .unwrap();
    q.for_each_chunk_raw(&mut registry, |chunk| {
        let col = chunk.columns[0] as *mut u32;
        for r in 0..chunk.len {
            if unsafe { *col.add(r) } % 3 == 0 {
                unsafe { *col.add(r) += 100 };
                chunk.mark_changed(r);
            }
        }
    });
    let mut written = logged(&registry, &mut cursor);
    written.sort();
    assert_eq!(written, vec![es[0], es[3], es[6], es[9]]);

    let mut all = registry
        .query_dynamic(QueryDesc {
            terms: vec![Access::Write(score)],
            ..Default::default()
        })
        .unwrap();
    all.par_for_each_chunk_raw(&mut registry, |_| {});
    let mut written = logged(&registry, &mut cursor);
    written.sort();
    assert_eq!(written, es, "a write term stamps every row it hands out");
}

#[test]
fn change_logs_record_the_kind_of_each_change() {
    let mut registry = Registry::new();
    let pos = registry.register::<Pos>();
    let a = registry.spawn((Vel { x: 0.0 },));
    let mut cursor = registry.track_changes(pos);
    registry.insert(a, (Pos { x: 1.0 },));
    registry.insert(a, (Pos { x: 2.0 },));
    registry.next_tick();
    registry.get_mut::<Pos>(a).unwrap().x = 3.0;
    registry.remove::<Pos>(a);
    let b = registry.spawn((Pos { x: 0.0 },));
    registry.despawn(b);
    let kinds: Vec<(Entity, ChangeKind)> =
        registry.read_change_kinds(&mut cursor).unwrap().collect();
    assert_eq!(
        kinds,
        vec![
            (a, ChangeKind::Inserted),
            (a, ChangeKind::Written),
            (a, ChangeKind::Written),
            (a, ChangeKind::Removed),
            (b, ChangeKind::Inserted),
            (b, ChangeKind::Despawned),
        ]
    );
}

#[test]
fn a_system_run_takes_one_tick_however_many_rows_it_writes() {
    let mut registry = Registry::new();
    let es: Vec<Entity> = (0..n(100_000))
        .map(|i| registry.spawn((Pos { x: i as f32 },)))
        .collect();
    let pos = registry.component_id::<Pos>().unwrap();
    let mut cursor = registry.track_changes(pos);
    let mut s = Schedule::new();
    s.add_system(Stage::Update, "writer", move |w: &mut Registry| {
        for &e in &es {
            w.get_mut::<Pos>(e).unwrap().x += 1.0;
            w.get_mut::<Pos>(e).unwrap().x += 1.0;
        }
    });
    let before = registry.change_tick();
    s.run(&mut registry);
    assert_eq!(registry.change_tick().wrapping_sub(before), 1);
    assert_eq!(
        logged(&registry, &mut cursor).len(),
        n(100_000),
        "one entry per row"
    );
}

#[test]
fn a_changed_filter_sees_writes_of_earlier_systems_and_runs() {
    let mut registry = Registry::new();
    let a = registry.spawn((Pos { x: 0.0 },));
    let b = registry.spawn((Pos { x: 0.0 },));
    let target = std::sync::Arc::new(std::sync::Mutex::new(a));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut s = Schedule::new();
    let t = target.clone();
    s.add_system(Stage::PreUpdate, "writer", move |w: &mut Registry| {
        let e = *t.lock().unwrap();
        w.get_mut::<Pos>(e).unwrap().x += 1.0;
    });
    let mut q = registry.query::<(Entity,)>().changed::<Pos>();
    let out = seen.clone();
    s.add_system(Stage::Update, "reader", move |w: &mut Registry| {
        let mut v = Vec::new();
        q.for_each(w, |(e,)| v.push(e));
        v.sort();
        out.lock().unwrap().push(v);
    });
    s.run(&mut registry);
    *target.lock().unwrap() = b;
    s.run(&mut registry);
    registry.get_mut::<Pos>(a).unwrap().x = 5.0;
    s.run(&mut registry);
    assert_eq!(*seen.lock().unwrap(), vec![vec![a, b], vec![b], vec![a, b]]);
}

#[test]
fn old_rows_are_unchanged_after_tick_wrap() {
    let mut registry = Registry::new();
    let old = registry.spawn((Pos { x: 0.0 },));
    let mut stale = registry.query::<(Entity,)>().changed::<Pos>();
    assert_eq!(stale.count(&mut registry), 1);

    registry.advance_ticks((1u64 << 31) + 12_345);
    let fresh = registry.spawn((Pos { x: 1.0 },));
    let mut recent = registry.query::<(Entity,)>().changed::<Pos>();
    assert_eq!(recent.count(&mut registry), 2, "a new query sees every row");
    registry.next_tick();
    let written = registry.spawn((Pos { x: 2.0 },));

    let mut seen = Vec::new();
    recent.for_each(&mut registry, |(e,)| seen.push(e));
    assert_eq!(
        seen,
        vec![written],
        "rows older than the last run are unchanged"
    );
    let mut seen = Vec::new();
    stale.for_each(&mut registry, |(e,)| seen.push(e));
    seen.sort();
    assert_eq!(
        seen,
        vec![fresh, written],
        "a reader idle past the wrap sees recent rows only"
    );
    assert!(registry.contains(old));

    registry.advance_ticks(3u64 << 31);
    registry.get_mut::<Pos>(old).unwrap().x = 1.0;
    let mut seen = Vec::new();
    recent.for_each(&mut registry, |(e,)| seen.push(e));
    assert_eq!(seen, vec![old], "still correct after more wraps");
}

#[test]
fn a_spawn_or_a_command_buffer_outside_a_run_takes_one_tick() {
    let mut registry = Registry::new();
    let before = registry.change_tick();
    let e = registry.spawn((Pos { x: 0.0 }, Vel { x: 0.0 }));
    assert_eq!(registry.change_tick().wrapping_sub(before), 1);

    let mut cmds = registry.commands();
    cmds.spawn((Pos { x: 1.0 },));
    cmds.insert(e, (Pos { x: 2.0 },));
    cmds.remove::<Vel>(e);
    let before = registry.change_tick();
    cmds.apply(&mut registry);
    assert_eq!(registry.change_tick().wrapping_sub(before), 1);
    assert!(!registry.in_run());
}
