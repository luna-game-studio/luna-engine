//! Shapes: what objects built the same way have in common. A shape is a prototype and a list
//! of property keys with their attributes; a property's position in the list is its slot in
//! the object.
//!
//! A shared shape never changes, and a runtime has one for each prototype and list
//! ([`Shapes`]): adding a property to an object looks for the shape with one more key and
//! makes it when there is none. A runtime's list of them does not keep a shape: the next
//! cycle pass frees one no object has. An object that was reshaped often, or has very many
//! properties, gets a shape of its own that changes in place, as QuickJS gives an object
//! whose shape it has to modify.

#![forbid(unsafe_code)]

use crate::limits::CELLS_PER_UNIT;
use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::atom::{Atom, Name};
use crate::heap::{Accounted, Copier, Heap, Kind, Ref, References, Trace, Tracer, Value};

/// A property's attributes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Flags(u8);

impl Flags {
    /// No attribute: a read-only, hidden, fixed data property.
    pub const NONE: Flags = Flags(0);
    /// The value can be assigned.
    pub const WRITABLE: Flags = Flags(1);
    /// `for…in` and `Object.keys` list the key.
    pub const ENUMERABLE: Flags = Flags(2);
    /// The property can be deleted and its attributes changed.
    pub const CONFIGURABLE: Flags = Flags(4);
    /// The slot holds a getter and a setter, not a value.
    pub const ACCESSOR: Flags = Flags(8);
    /// The slot holds a variable reference, and the property's value is what that holds:
    /// an element of `arguments` that is one of the function's parameters.
    pub const VARREF: Flags = Flags(16);
    /// Writable, enumerable and configurable: what an assignment creates.
    pub const ALL: Flags = Flags(7);

    /// Whether every attribute of `other` is set.
    pub const fn has(self, other: Flags) -> bool {
        self.0 & other.0 == other.0
    }

    /// These attributes and `other`'s.
    pub const fn with(self, other: Flags) -> Flags {
        Flags(self.0 | other.0)
    }

    /// These attributes without `other`'s.
    pub const fn without(self, other: Flags) -> Flags {
        Flags(self.0 & !other.0)
    }

    /// These attributes with `other` set or cleared.
    pub const fn set(self, other: Flags, on: bool) -> Flags {
        if on {
            self.with(other)
        } else {
            self.without(other)
        }
    }
}

/// A property of a shape: its key and attributes. Its slot is its position.
#[derive(Clone)]
pub struct Prop {
    /// The key, held so that its atom lives as long as the shape.
    pub key: Name,
    /// The attributes.
    pub flags: Flags,
}

/// A map from atoms, which hash as their own 32 bits.
pub type AtomMap<V> = HashMap<Atom, V, BuildHasherDefault<IdHasher>>;

/// The hasher of [`AtomMap`]: an atom's id, spread over the word.
#[derive(Default)]
pub struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u32(u32::from(*byte));
        }
    }

    fn write_u32(&mut self, id: u32) {
        self.0 = (self.0 ^ u64::from(id)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// Above this many properties a shape finds a key through a map.
const LINEAR: usize = 8;

/// The identity the next shape, or the next change of a shape of an object's own, takes.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// A prototype and a list of property keys with their attributes.
pub struct Shape {
    /// What inline caches tell shapes apart by: never another shape's, and a new one at each
    /// change of a shape of an object's own.
    id: u64,
    proto: Value,
    props: Vec<Prop>,
    /// The shared shapes made from this one by adding a property: each has this one's
    /// properties and one more. Weak, as the runtime's list of shapes is. Boxed, so that a
    /// shape without any takes one word for them.
    #[allow(clippy::box_collection)]
    transitions: Option<Box<Vec<Ref<Shape>>>>,
    /// The slot of each key, once there are more than a scan finds quickly.
    index: Option<AtomMap<u32>>,
    /// A hash of the prototype and the list, by which a shared shape is found.
    hash: u32,
    shared: bool,
}

/// The most shapes made from a shape by adding a property that it keeps a list of.
const TRANSITIONS: usize = 8;

impl Accounted for Shape {
    const SIZE: u64 = 120;

    fn extra(&self) -> u64 {
        let per_prop = if self.index.is_some() { 40 } else { 24 };
        let transitions = self.transitions.as_ref();
        let transitions = transitions.map_or(0, |list| 24 + 8 * list.capacity() as u64);
        per_prop * self.props.len() as u64 + transitions
    }
}

impl Trace for Shape {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        // The keys refer to strings and symbols, which hold no reference a cycle needs.
        tracer.value(&self.proto);
        self.transitions
            .iter()
            .flat_map(|list| list.iter())
            .for_each(|shape| tracer.weak(shape));
    }

    const COPIES: bool = true;

    /// The hash of a copy follows its prototype's new address.
    fn copy(&self, copier: &mut Copier<'_>) -> Shape {
        let props = (self.props.iter())
            .map(|prop| Prop {
                key: prop.key.copy(copier),
                flags: prop.flags,
            })
            .collect();
        Shape::new(copier.value(&self.proto), props, self.shared)
    }
}

fn mix(hash: u32, word: u32) -> u32 {
    (hash ^ word).wrapping_mul(0x9E37_79B1).rotate_left(15)
}

fn mix_prop(hash: u32, atom: Atom, flags: Flags) -> u32 {
    mix(mix(hash, atom.id()), u32::from(flags.0))
}

impl Shape {
    fn new(proto: Value, props: Vec<Prop>, shared: bool) -> Shape {
        // The address tells prototypes apart; it only picks where a shape is looked for.
        let bits = proto.bits();
        let start = mix(mix(0, bits as u32), (bits >> 32) as u32);
        let hash = props.iter().fold(start, |hash, prop| {
            mix_prop(hash, prop.key.atom(), prop.flags)
        });
        let mut shape = Shape {
            id: next_id(),
            proto,
            props,
            transitions: None,
            index: None,
            hash,
            shared,
        };
        shape.reindex();
        shape
    }

    /// Builds or drops the map after the list changed otherwise than at its end.
    fn reindex(&mut self) {
        let slots = self.props.iter().zip(0..);
        self.index = (self.props.len() > LINEAR)
            .then(|| slots.map(|(prop, slot)| (prop.key.atom(), slot)).collect());
    }

    /// The shape's identity: equal for two shapes only when they are one, and new each time
    /// a shape of an object's own changes.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The prototype: an object or `null`.
    pub fn proto(&self) -> &Value {
        &self.proto
    }

    /// The properties, in the order of their slots.
    pub fn props(&self) -> &[Prop] {
        &self.props
    }

    /// How many properties the shape has.
    pub fn len(&self) -> usize {
        self.props.len()
    }

    /// Whether the shape has no property.
    pub fn is_empty(&self) -> bool {
        self.props.is_empty()
    }

    /// Whether any number of objects may have this shape, which then never changes. If not,
    /// it is one object's own.
    pub fn is_shared(&self) -> bool {
        self.shared
    }

    /// The slot and the attributes of the property `atom`.
    pub fn find(&self, atom: Atom) -> Option<(u32, Flags)> {
        let slot = match &self.index {
            Some(index) => *index.get(&atom)?,
            None => self.props.iter().position(|prop| prop.key.atom() == atom)? as u32,
        };
        Some((slot, self.props[slot as usize].flags))
    }

    /// Whether this shape is `proto` and `props` followed by `last`.
    fn is(&self, proto: &Value, props: &[Prop], last: Option<(Atom, Flags)>) -> bool {
        let same = |prop: &Prop, atom, flags| prop.key.atom() == atom && prop.flags == flags;
        let rest = match (last, self.props.split_last()) {
            (None, _) => &self.props[..],
            (Some((atom, flags)), Some((end, rest))) if same(end, atom, flags) => rest,
            _ => return false,
        };
        self.proto.bits() == proto.bits()
            && rest.len() == props.len()
            && (rest.iter().zip(props)).all(|(a, b)| same(a, b.key.atom(), b.flags))
    }

    // What a shape of an object's own does in place.

    fn own(&mut self) {
        assert!(!self.shared, "a shared shape never changes");
        self.id = next_id();
    }

    pub(crate) fn push(&mut self, key: Name, flags: Flags) {
        self.own();
        let slot = self.props.len() as u32;
        if let Some(index) = &mut self.index {
            index.insert(key.atom(), slot);
        }
        self.props.push(Prop { key, flags });
        if self.index.is_none() {
            self.reindex();
        }
    }

    pub(crate) fn remove(&mut self, slot: u32) {
        self.own();
        // shortcut: every later key moves down, as its slot does in the object; mark the
        // key deleted and compact now and then, as QuickJS does, when objects used as maps
        // delete from the middle of very many keys.
        self.props.remove(slot as usize);
        self.reindex();
    }

    /// Takes out the properties whose slots `gone` marks, in one pass.
    pub(crate) fn remove_all(&mut self, gone: &[bool]) {
        self.own();
        let mut slots = gone.iter();
        self.props
            .retain(|_| !slots.next().expect("a mark for each property"));
        self.reindex();
    }

    pub(crate) fn reflag(&mut self, slot: u32, flags: Flags) {
        self.own();
        self.props[slot as usize].flags = flags;
    }

    pub(crate) fn set_proto(&mut self, proto: Value) {
        self.own();
        self.proto = proto;
    }
}

/// Every shared shape of a runtime, in the order they were made. The references are weak:
/// a shape lives while an object has it, and a cycle pass frees the others.
pub struct ShapeList(Vec<Ref<Shape>>);

impl Accounted for ShapeList {
    const SIZE: u64 = 56;
}

impl Trace for ShapeList {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        self.0.iter().for_each(|shape| tracer.weak(shape));
    }

    const COPIES: bool = true;

    fn copy(&self, copier: &mut Copier<'_>) -> ShapeList {
        ShapeList(self.0.iter().map(|shape| copier.cell(shape)).collect())
    }
}

/// The shared shapes of a runtime, one for each prototype and list of properties in use.
pub struct Shapes {
    list: Ref<ShapeList>,
    /// Where in the list the shapes of each hash are.
    by_hash: HashMap<u32, Vec<u32>, BuildHasherDefault<IdHasher>>,
    /// How many cycle passes the heap had run when the freed shapes were last taken out.
    swept: u64,
    /// The shapes of a hash compared past the fourth of each lookup, which the runtime
    /// charges as fuel: a script can make the hashes collide.
    excess: Cell<u64>,
}

impl Shapes {
    pub(crate) fn new(heap: &mut Heap) -> Shapes {
        Shapes {
            list: heap.alloc(ShapeList(Vec::new())),
            by_hash: HashMap::default(),
            swept: heap.passes(),
            excess: Cell::new(0),
        }
    }

    /// The shapes' copy for the heap `copier` copies into; [`Shapes::index`] finds them once
    /// the copy is finished.
    pub(crate) fn copy(&self, copier: &mut Copier<'_>) -> Shapes {
        Shapes {
            list: copier.cell(&self.list),
            by_hash: HashMap::default(),
            swept: 0,
            excess: Cell::new(0),
        }
    }

    /// Finds the shapes of the list by their hashes again, as after a pass, in `heap`.
    pub(crate) fn index(&mut self, heap: &mut Heap) {
        self.swept = heap.passes().wrapping_sub(1);
        self.sweep(heap);
        self.excess.set(0);
    }

    /// Takes out the shapes a cycle pass freed since the last time.
    pub(crate) fn sweep(&mut self, heap: &mut Heap) {
        if self.swept == heap.passes() {
            return;
        }
        self.swept = heap.passes();
        // The shapes visited are owed as fuel at the cycle passes' rate.
        let visited = heap.get(&self.list).0.len() as u64;
        self.excess
            .set(self.excess.get() + visited.div_ceil(CELLS_PER_UNIT));
        heap.get_mut(&self.list).0.retain(Ref::has_payload);
        self.by_hash.clear();
        for (shape, position) in heap.get(&self.list).0.iter().zip(0..) {
            let hash = heap.get(shape).hash;
            self.by_hash.entry(hash).or_default().push(position);
        }
    }

    fn find(&self, heap: &Heap, hash: u32, is: impl Fn(&Shape) -> bool) -> Option<Ref<Shape>> {
        let list = &heap.get(&self.list).0;
        let candidates = self.by_hash.get(&hash)?.iter();
        let mut compared: u64 = 0;
        let found = candidates
            .map(|position| &list[*position as usize])
            .find(|shape| {
                compared += 1;
                is(heap.get(shape))
            })
            .cloned();
        let excess = compared.saturating_sub(4);
        self.excess.set(self.excess.get() + excess);
        found
    }

    /// The shapes compared past the fourth of each lookup since the last time this was
    /// asked.
    pub(crate) fn owes(&self) -> bool {
        self.excess.get() != 0
    }

    pub(crate) fn take_excess(&mut self) -> u64 {
        self.excess.take()
    }

    fn insert(&mut self, heap: &mut Heap, shape: Shape) -> Ref<Shape> {
        let hash = shape.hash;
        let shape = heap.alloc(shape);
        // The allocation may have run a pass: the positions are those after it.
        self.sweep(heap);
        let list = &mut heap.get_mut(&self.list).0;
        self.by_hash
            .entry(hash)
            .or_default()
            .push(list.len() as u32);
        list.push(shape.clone());
        shape
    }

    /// The shared shape of `proto` and `props`.
    pub(crate) fn of(&mut self, heap: &mut Heap, proto: &Value, props: Vec<Prop>) -> Ref<Shape> {
        self.sweep(heap);
        let shape = Shape::new(proto.clone(), props, true);
        let found = self.find(heap, shape.hash, |other| {
            other.is(&shape.proto, &shape.props, None)
        });
        found.unwrap_or_else(|| self.insert(heap, shape))
    }

    /// The shared shape of `shape`'s properties followed by `key`: the one that exists, or
    /// a new one.
    pub(crate) fn add(
        &mut self,
        heap: &mut Heap,
        shape: &Ref<Shape>,
        key: &Name,
        flags: Flags,
    ) -> Ref<Shape> {
        self.sweep(heap);
        let from = heap.get(shape);
        // A transition made before: its shape's last property is the one added. One a cycle
        // pass freed is let go.
        let made = |next: &Ref<Shape>| {
            next.has_payload()
                && heap
                    .get(next)
                    .props
                    .last()
                    .is_some_and(|prop| prop.key.atom() == key.atom() && prop.flags == flags)
        };
        if let Some(next) = from
            .transitions
            .iter()
            .flat_map(|list| list.iter())
            .find(|next| made(next))
        {
            return next.clone();
        }
        let hash = mix_prop(from.hash, key.atom(), flags);
        let last = Some((key.atom(), flags));
        let found = self.find(heap, hash, |other| other.is(&from.proto, &from.props, last));
        let next = found.unwrap_or_else(|| {
            let from = heap.get(shape);
            let mut props = from.props.clone();
            props.push(Prop {
                key: key.clone(),
                flags,
            });
            let next = Shape::new(from.proto.clone(), props, true);
            debug_assert_eq!(next.hash, hash);
            self.insert(heap, next)
        });
        // The first few shapes made from this one are kept; past them a shape is found by its
        // hash, whose probes past the fourth are charged.
        let transitions = heap.get_mut(shape).transitions.get_or_insert_default();
        if transitions.len() == TRANSITIONS {
            transitions.retain(Ref::has_payload);
        }
        if transitions.len() < TRANSITIONS {
            transitions.push(next.clone());
            heap.reaccount(shape);
        }
        next
    }

    /// A copy of `shape` that one object owns and changes in place.
    pub(crate) fn own(heap: &mut Heap, shape: &Ref<Shape>) -> Ref<Shape> {
        let from = heap.get(shape);
        let own = Shape::new(from.proto.clone(), from.props.clone(), false);
        heap.alloc(own)
    }
}
