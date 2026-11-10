//! Contact and trigger records: the module's contact listener appends what the step's workers
//! report to per-thread buffers; after each fixed step the records are sorted by (entity1,
//! entity2, sub_shape1, sub_shape2, kind), so the channels hold the same records for any thread
//! count, and `luna.physics.events` sends them.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use luna_ecs::{ChannelDesc, Component, Entity, Registry, component};
use luna_physics::body::{Body, BodyId};
use luna_physics::contact::{ContactListener, ContactManifold, ContactSettings, SubShapeIdPair};
use luna_physics::math::{Vec3A, to_rvec3, to_vec3a};
use luna_physics::stream::{StreamIn, StreamOut};

use crate::RigidBody;

component! {
    /// Two bodies' sub shapes began or ended touching in fixed step `step`. `entity1 < entity2`;
    /// `point` (world space) and `normal` (pointing from entity1 to entity2) are those of the
    /// contact when it began, `relative_speed` the speed (m/s) at which the bodies approached
    /// along the normal; all three are zero in an `ENDED` record.
    pub struct ContactEvent {
        pub step: u64,
        pub entity1: Entity,
        pub entity2: Entity,
        pub sub_shape1: u32,
        pub sub_shape2: u32,
        #[values(began = ContactEvent::BEGAN, ended = ContactEvent::ENDED)]
        pub kind: u32,
        #[unit(m)]
        pub point: [f32; 3],
        pub normal: [f32; 3],
        #[unit(m/s)]
        pub relative_speed: f32,
    }
}

impl ContactEvent {
    pub const BEGAN: u32 = 0;
    pub const ENDED: u32 = 1;
}

component! {
    /// A body's sub shape `sub_shape_other` entered or left a sensor in fixed step `step`.
    pub struct TriggerEvent {
        pub step: u64,
        pub sensor: Entity,
        pub other: Entity,
        pub sub_shape_other: u32,
        #[values(entered = TriggerEvent::ENTERED, exited = TriggerEvent::EXITED)]
        pub kind: u32,
    }
}

impl TriggerEvent {
    pub const ENTERED: u32 = 0;
    pub const EXITED: u32 = 1;
}

/// Events each channel keeps.
const CAPACITY: u32 = 8192;
/// Buffers the listener appends to, picked by worker thread.
const BUFFERS: usize = 64;

/// Whether a body of `rb` reports: it asked for contacts, or it is a sensor that did not opt out.
pub(crate) fn reports(rb: &RigidBody) -> bool {
    rb.events & RigidBody::CONTACTS != 0 || (rb.sensor && rb.events & RigidBody::NO_TRIGGERS == 0)
}

/// A touching sub shape pair in entity order; `sensor` is 1 or 2 when that entity is a sensor.
#[derive(Clone, Copy)]
pub(crate) struct Pair {
    entity1: Entity,
    entity2: Entity,
    sub_shape1: u32,
    sub_shape2: u32,
    sensor: u8,
}

#[derive(Clone, Copy)]
struct Record {
    pair: Pair,
    kind: u32,
    point: [f32; 3],
    normal: [f32; 3],
    relative_speed: f32,
}

/// The module's contact listener, shared with the physics world it is installed in.
pub(crate) struct Contacts {
    /// Whether the body in each slot reports, by body index.
    reports: Vec<AtomicBool>,
    buffers: Vec<Mutex<Vec<Record>>>,
    /// The pairs that sent a began record and no ended one yet; saved with the physics state.
    open: Mutex<Open>,
}

/// Contact pairs that began and did not end, by the bodies' sub shapes.
pub(crate) type Open = HashMap<SubShapeIdPair, Pair>;

impl Contacts {
    pub(crate) fn new(max_bodies: u32) -> Self {
        Contacts {
            reports: (0..max_bodies).map(|_| AtomicBool::new(false)).collect(),
            buffers: (0..BUFFERS).map(|_| Mutex::default()).collect(),
            open: Mutex::default(),
        }
    }

    pub(crate) fn set_reports(&self, id: BodyId, on: bool) {
        if let Some(r) = self.reports.get(id.index() as usize) {
            r.store(on, Relaxed);
        }
    }

    fn reports(&self, b: &Body) -> bool {
        self.reports
            .get(b.id().index() as usize)
            .is_some_and(|r| r.load(Relaxed))
    }

    /// Writes the open pairs, sorted by bodies and sub shapes.
    pub(crate) fn save_open(&self, out: &mut dyn StreamOut) {
        let open = self.open.lock().unwrap();
        let mut pairs: Vec<_> = open.iter().collect();
        pairs.sort_unstable_by_key(|(k, _)| **k);
        out.write(&(pairs.len() as u32));
        for (k, p) in pairs {
            out.write(&k.body1);
            out.write(&k.sub_shape_id1);
            out.write(&k.body2);
            out.write(&k.sub_shape_id2);
            out.write(&p.entity1.to_bits());
            out.write(&p.entity2.to_bits());
            out.write(&p.sub_shape1);
            out.write(&p.sub_shape2);
            out.write(&p.sensor);
        }
    }

    /// Reads what [`save_open`](Self::save_open) wrote; `None` when it is cut off or names no
    /// entity.
    pub(crate) fn read_open(inp: &mut dyn StreamIn) -> Option<Open> {
        #[allow(
            clippy::disallowed_methods,
            reason = "only looked up by key; saving sorts the pairs"
        )]
        let mut open = Open::new();
        for _ in 0..inp.read_value::<u32>() {
            let key = SubShapeIdPair {
                body1: inp.read_value(),
                sub_shape_id1: inp.read_value(),
                body2: inp.read_value(),
                sub_shape_id2: inp.read_value(),
            };
            let pair = Pair {
                entity1: Entity::from_bits(inp.read_value())?,
                entity2: Entity::from_bits(inp.read_value())?,
                sub_shape1: inp.read_value(),
                sub_shape2: inp.read_value(),
                sensor: inp.read_value(),
            };
            if inp.is_failed() || pair.sensor > 2 {
                return None;
            }
            open.insert(key, pair);
        }
        (!inp.is_failed()).then_some(open)
    }

    pub(crate) fn set_open(&self, open: Open) {
        *self.open.lock().unwrap() = open;
    }

    fn push(&self, r: Record) {
        let i = rayon::current_thread_index().map_or(0, |i| i + 1) % BUFFERS;
        self.buffers[i].lock().unwrap().push(r);
    }

    /// Moves the records of the step just run, sorted, into `contacts` and `triggers`.
    pub(crate) fn drain(
        &self,
        step: u64,
        contacts: &mut Vec<ContactEvent>,
        triggers: &mut Vec<TriggerEvent>,
    ) {
        let mut all = Vec::new();
        for b in &self.buffers {
            all.append(&mut b.lock().unwrap());
        }
        all.sort_unstable_by_key(|r| {
            let p = &r.pair;
            let (e1, e2) = (p.entity1.to_bits(), p.entity2.to_bits());
            (e1, e2, p.sub_shape1, p.sub_shape2, r.kind)
        });
        for r in all {
            let p = r.pair;
            if p.sensor == 0 {
                contacts.push(ContactEvent {
                    step,
                    entity1: p.entity1,
                    entity2: p.entity2,
                    sub_shape1: p.sub_shape1,
                    sub_shape2: p.sub_shape2,
                    kind: r.kind,
                    point: r.point,
                    normal: r.normal,
                    relative_speed: r.relative_speed,
                });
                continue;
            }
            let (sensor, other, sub_shape_other) = match p.sensor {
                1 => (p.entity1, p.entity2, p.sub_shape2),
                _ => (p.entity2, p.entity1, p.sub_shape1),
            };
            triggers.push(TriggerEvent {
                step,
                sensor,
                other,
                sub_shape_other,
                kind: r.kind,
            });
        }
    }
}

impl ContactListener for Contacts {
    fn on_contact_added(
        &self,
        b1: &Body,
        b2: &Body,
        m: &ContactManifold,
        _settings: &mut ContactSettings,
    ) {
        if !self.reports(b1) && !self.reports(b2) {
            return;
        }
        let (Some(e1), Some(e2)) = (
            Entity::from_bits(b1.user_data()),
            Entity::from_bits(b2.user_data()),
        ) else {
            return;
        };
        let (on1, on2) = (
            &m.relative_contact_points_on1,
            &m.relative_contact_points_on2,
        );
        let n = on1.len();
        let sum: Vec3A = (0..n).map(|i| on1[i] + on2[i]).sum();
        let point = m.base_offset + to_rvec3(sum / (2 * n.max(1)) as f32);
        let normal = m.world_space_normal;
        let speed = (b1.point_velocity(point) - b2.point_velocity(point)).dot(normal);
        let sensor = if b1.is_sensor() {
            1
        } else if b2.is_sensor() {
            2
        } else {
            0
        };
        let (s1, s2) = (m.sub_shape_id1.value(), m.sub_shape_id2.value());
        let (pair, normal) = if e1.to_bits() < e2.to_bits() {
            (
                Pair {
                    entity1: e1,
                    entity2: e2,
                    sub_shape1: s1,
                    sub_shape2: s2,
                    sensor,
                },
                normal,
            )
        } else {
            let sensor = [0, 2, 1][sensor as usize];
            (
                Pair {
                    entity1: e2,
                    entity2: e1,
                    sub_shape1: s2,
                    sub_shape2: s1,
                    sensor,
                },
                -normal,
            )
        };
        let key = SubShapeIdPair {
            body1: b1.id(),
            sub_shape_id1: m.sub_shape_id1,
            body2: b2.id(),
            sub_shape_id2: m.sub_shape_id2,
        };
        self.open.lock().unwrap().insert(key, pair);
        self.push(Record {
            pair,
            kind: ContactEvent::BEGAN,
            point: to_vec3a(point).to_array(),
            normal: normal.to_array(),
            relative_speed: speed,
        });
    }

    fn on_contact_removed(&self, key: &SubShapeIdPair) {
        if let Some(pair) = self.open.lock().unwrap().remove(key) {
            self.push(Record {
                pair,
                kind: ContactEvent::ENDED,
                point: [0.0; 3],
                normal: [0.0; 3],
                relative_speed: 0.0,
            });
        }
    }
}

/// Registers the `ContactEvent` and `TriggerEvent` channels.
pub(crate) fn register(registry: &mut Registry) {
    for record in [ContactEvent::descriptor(), TriggerEvent::descriptor()] {
        registry
            .register_channel(ChannelDesc {
                record,
                capacity: CAPACITY,
                payload_bytes: 0,
            })
            .expect("the physics event records are valid descriptors");
    }
}

/// `luna.physics.events`: sends the records of the fixed steps run since its last run.
pub(crate) fn send(registry: &mut Registry) {
    let Some(mut physics) = crate::physics_of_mut(registry) else {
        return;
    };
    let contacts = std::mem::take(&mut physics.contact_events);
    let triggers = std::mem::take(&mut physics.trigger_events);
    drop(physics);
    send_all(registry, &contacts);
    send_all(registry, &triggers);
}

fn send_all<T: Component>(registry: &mut Registry, records: &[T]) {
    let Some(ch) = registry.channel_id(T::NAME) else {
        return;
    };
    for r in records {
        // SAFETY: both records are `repr(C)` plain data without padding.
        let bytes =
            unsafe { std::slice::from_raw_parts(r as *const T as *const u8, size_of::<T>()) };
        registry
            .send_event(ch, bytes, &[])
            .expect("the record fits its channel");
    }
}
