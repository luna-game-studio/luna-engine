use luna_ecs::{
    ChannelDesc, ChannelId, Component, ComponentDesc, EcsError, Entity, EventCursor, Missed, Registry,
    component,
};

component! { pub struct Pos { pub x: f32 } }
component! { pub struct Hit { pub target: Entity, pub amount: u32, pub pad: u32 } }

fn n(full: u32) -> u32 {
    if cfg!(miri) { full / 50 } else { full }
}

fn hit_channel(registry: &mut Registry, capacity: u32, payload_bytes: u32) -> ChannelId {
    registry
        .register_channel(ChannelDesc {
            record: Hit::descriptor(),
            capacity,
            payload_bytes,
        })
        .unwrap()
}

fn bytes(h: &Hit) -> Vec<u8> {
    // SAFETY: `Hit` is two u32 after an 8-byte id, no padding.
    unsafe { std::slice::from_raw_parts(h as *const Hit as *const u8, size_of::<Hit>()) }.to_vec()
}

fn hit(record: &[u8]) -> Hit {
    assert_eq!(record.len(), size_of::<Hit>());
    // SAFETY: the record is a `Hit`'s bytes.
    unsafe { (record.as_ptr() as *const Hit).read_unaligned() }
}

/// `(seq, amount, payload)` of every event after the cursor.
fn read(registry: &Registry, cursor: &mut EventCursor) -> Result<Vec<(u64, u32, Vec<u8>)>, Missed> {
    Ok(registry
        .read_events(cursor)?
        .map(|ev| (ev.seq, hit(ev.record).amount, ev.payload.to_vec()))
        .collect())
}

fn send(registry: &mut Registry, ch: ChannelId, e: Entity, amount: u32, payload: &[u8]) -> u64 {
    let h = Hit {
        target: e,
        amount,
        pad: 0,
    };
    registry.send_event(ch, &bytes(&h), payload).unwrap()
}

#[test]
fn a_channel_is_named_by_its_record_and_registers_once() {
    let mut registry = Registry::new();
    let ch = hit_channel(&mut registry, 16, 1024);
    assert_eq!(hit_channel(&mut registry, 16, 1024), ch);
    assert_eq!(registry.channel_id(Hit::NAME), Some(ch));
    assert_eq!(registry.channel_desc(ch).unwrap().record, Hit::descriptor());

    let other = ComponentDesc::opaque(Hit::NAME, 4, 4);
    let clash = registry.register_channel(ChannelDesc {
        record: other,
        capacity: 16,
        payload_bytes: 0,
    });
    assert_eq!(clash, Err(EcsError::LayoutMismatch(Hit::NAME.into())));
    let empty = registry.register_channel(ChannelDesc {
        record: ComponentDesc::opaque("x", 4, 4),
        capacity: 0,
        payload_bytes: 0,
    });
    assert!(matches!(empty, Err(EcsError::InvalidDescriptor(_))));
}

#[test]
fn a_reader_gets_the_records_and_payloads_sent_after_its_cursor_in_order() {
    let mut registry = Registry::new();
    let ch = hit_channel(&mut registry, 16, 1024);
    let e = registry.spawn((Pos { x: 0.0 },));
    assert_eq!(send(&mut registry, ch, e, 1, b""), 0);
    let mut cursor = registry.channel_cursor(ch);
    assert_eq!(
        read(&registry, &mut cursor).unwrap(),
        vec![],
        "starts at the end"
    );

    assert_eq!(send(&mut registry, ch, e, 2, b"two"), 1);
    assert_eq!(send(&mut registry, ch, e, 3, b""), 2);
    assert_eq!(
        read(&registry, &mut cursor).unwrap(),
        vec![(1, 2, b"two".to_vec()), (2, 3, vec![])]
    );
    assert_eq!(read(&registry, &mut cursor).unwrap(), vec![], "read once");

    let mut from_start = EventCursor {
        channel: ch,
        next: 0,
    };
    assert_eq!(read(&registry, &mut from_start).unwrap().len(), 3);
}

#[test]
fn a_reader_behind_the_record_bound_is_told_how_many_it_missed() {
    let mut registry = Registry::new();
    let ch = hit_channel(&mut registry, 4, 1024);
    let e = registry.spawn((Pos { x: 0.0 },));
    let mut cursor = registry.channel_cursor(ch);
    for i in 0..6 {
        send(&mut registry, ch, e, i, b"");
    }
    assert_eq!(read(&registry, &mut cursor), Err(Missed { lost: 2 }));
    let kept: Vec<u64> = read(&registry, &mut cursor)
        .unwrap()
        .iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(
        kept,
        vec![2, 3, 4, 5],
        "the cursor moved to the oldest record"
    );
}

#[test]
fn the_payload_bound_drops_the_oldest_events_and_rejects_oversized_payloads() {
    let mut registry = Registry::new();
    let ch = hit_channel(&mut registry, 100, 10);
    let e = registry.spawn((Pos { x: 0.0 },));
    let mut cursor = registry.channel_cursor(ch);
    for i in 0..4 {
        send(&mut registry, ch, e, i, b"four");
    }
    assert_eq!(read(&registry, &mut cursor), Err(Missed { lost: 2 }));
    assert_eq!(read(&registry, &mut cursor).unwrap().len(), 2);

    let big = registry.send_event(
        ch,
        &bytes(&Hit {
            target: e,
            amount: 0,
            pad: 0,
        }),
        &[0; 11],
    );
    assert!(
        matches!(big, Err(EcsError::PayloadTooLarge { .. })),
        "{big:?}"
    );
    let short = registry.send_event(ch, &[0; 3], b"");
    assert!(
        matches!(short, Err(EcsError::SizeMismatch { .. })),
        "{short:?}"
    );
    let unknown = ChannelId(7);
    assert_eq!(
        registry.send_event(unknown, &[0; 16], b""),
        Err(EcsError::UnknownChannel(unknown))
    );
}

#[test]
fn events_sent_from_parallel_queries_are_logged_in_row_order_whatever_the_thread_count() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let mut registry = Registry::new();
            let ch = hit_channel(&mut registry, 100_000, 1 << 20);
            for i in 0..n(20_000) {
                registry.spawn((Pos { x: i as f32 },));
            }
            registry.query::<(Entity, &Pos)>().par_for_each_with_commands(
                &mut registry,
                |cmds, (e, p)| {
                    if (p.x as u32).is_multiple_of(3) {
                        let h = Hit {
                            target: e,
                            amount: p.x as u32,
                            pad: 0,
                        };
                        cmds.send_event(ch, &bytes(&h), p.x.to_string().as_bytes());
                    }
                },
            );
            let mut cursor = EventCursor {
                channel: ch,
                next: 0,
            };
            read(&registry, &mut cursor).unwrap()
        })
    };
    let one = run(1);
    assert_eq!(one.len() as u32, n(20_000).div_ceil(3));
    assert!(one.windows(2).all(|w| w[0].1 < w[1].1), "row order");
    assert_eq!(one, run(8));
}

#[test]
fn a_full_channel_keeps_the_newest_records_and_payloads_over_many_sends() {
    let mut registry = Registry::new();
    let ch = hit_channel(&mut registry, 5, 64);
    let e = registry.spawn((Pos { x: 0.0 },));
    let sent = n(10_000);
    for i in 0..sent {
        let payload = vec![i as u8; (i % 7) as usize];
        send(&mut registry, ch, e, i, &payload);
    }
    let last = sent as u64;
    let mut cursor = EventCursor {
        channel: ch,
        next: last - 5,
    };
    let want: Vec<(u64, u32, Vec<u8>)> = (last - 5..last)
        .map(|s| (s, s as u32, vec![s as u8; (s % 7) as usize]))
        .collect();
    assert_eq!(read(&registry, &mut cursor), Ok(want));
}

#[test]
fn a_channel_is_found_by_its_record_name() {
    let mut registry = Registry::new();
    let ch = hit_channel(&mut registry, 4, 0);
    assert_eq!(registry.channel_id(Hit::NAME), Some(ch));
    assert_eq!(registry.channel_id("nope"), None);
}
