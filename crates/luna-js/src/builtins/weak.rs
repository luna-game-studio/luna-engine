//! `WeakMap` and `WeakSet` (ECMA-262 24.3 and 24.4): entries whose key is held weakly, an
//! ephemeron of the cycle pass, so that an entry goes with its key and a value reachable
//! only through its dead key goes with it. And what a runtime does when cells held weakly
//! die: their entries leave the tables that held them, a `WeakRef` lets its target go, and
//! a `FinalizationRegistry` gets a cleanup job.

use std::collections::{HashMap, HashSet};

use super::arg;
use super::map::{add_from, made, table_bytes};
use crate::atom::Symbol;
use crate::heap::{Heap, Ref, Tracer, Value, Weak};
use crate::job::Job;
use crate::object::{Call, Class, Completion, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};

/// The entries of a `WeakMap` or `WeakSet` by their key's id; a set's values are
/// `undefined`.
#[derive(Default)]
pub struct WeakTable {
    entries: HashMap<usize, (Weak, Value)>,
    /// The most entries it held at once, which its counted size follows.
    most: usize,
}

impl WeakTable {
    /// Whether it has no entry.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// A copy of an empty table for another heap.
    pub(crate) fn copy_empty(&self) -> WeakTable {
        assert!(
            self.entries.is_empty(),
            "a weak table with entries was copied"
        );
        WeakTable {
            entries: HashMap::new(),
            most: self.most,
        }
    }

    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        for (key, value) in self.entries.values() {
            tracer.ephemeron(key, value);
        }
    }

    /// The table as allocated for the most entries it held, which stays when the keys die.
    pub(crate) fn accounted(&self) -> u64 {
        table_bytes(self.most, size_of::<(usize, (Weak, Value))>())
    }

    /// Drops the entry of the dead key `id`, if it has one.
    pub(crate) fn forget(&mut self, id: usize) {
        if self
            .entries
            .get(&id)
            .is_some_and(|(key, _)| !key.is_alive())
        {
            self.entries.remove(&id);
        }
    }
}

/// The objects that hold a cell weakly, told when it dies; and how many there were the
/// last time the dead ones were taken out.
#[derive(Default)]
pub(crate) struct Holders {
    list: Vec<Weak>,
    pruned: usize,
}

/// What the runtime holds for each holder of a cell held weakly, counted against the cap:
/// the weak reference, its share of the table, and the cell of a holder that died, whose
/// memory stays while the reference does.
const HOLDER_BYTES: u64 = 16 + 48 + 128;

/// How many holders the runtime keeps, and the room under the cap they take.
#[derive(Default)]
pub(crate) struct HolderRoom {
    count: u64,
    room: Option<Ref<Room>>,
}

/// Whether `value` can be a weak key, a weak reference's target or a finalization
/// registry's: an object, or a symbol `Symbol.for` did not make.
pub(crate) fn can_be_held_weakly(rt: &Runtime, value: &Value) -> bool {
    if value.is::<JsObject>() {
        return true;
    }
    match Symbol::from_value(value) {
        Some(symbol) => !rt.symbol_registry.1.contains_key(&symbol.name().atom()),
        None => false,
    }
}

impl Runtime {
    /// A weak reference to `key`, which can be held weakly, held by `holder`: when the key
    /// dies, the runtime tells the holder.
    pub(crate) fn hold_weakly(&mut self, key: &Value, holder: &Value) -> Result<Weak, Exception> {
        let count = self.holder_room.count + 1;
        if self
            .holder_room
            .room
            .as_ref()
            .is_none_or(|room| room.bytes() < count * HOLDER_BYTES)
        {
            drop(self.holder_room.room.take());
            self.holder_room.room = Some(self.room(2 * count * HOLDER_BYTES)?);
        }
        let weak = self
            .heap
            .downgrade(key)
            .expect("a key held weakly is a cell");
        let holder = self.heap.downgrade(holder).expect("a holder is an object");
        let holders = self.weak_holders.entry(weak.id()).or_default();
        // The holders that died, and a holder listed again, are taken out each time the
        // list doubles, a unit each.
        if holders.list.len() >= 2 * holders.pruned.max(8) {
            let walked = holders.list.len();
            let mut seen = HashSet::new();
            holders
                .list
                .retain(|holder| holder.is_alive() && seen.insert(holder.id()));
            holders.pruned = holders.list.len();
            self.holder_room.count -= (walked - holders.pruned) as u64;
            self.owed += walked as u64;
        }
        self.holder_room.count += 1;
        self.weak_holders
            .get_mut(&weak.id())
            .expect("made above")
            .list
            .push(holder);
        Ok(weak)
    }

    /// Tells the holders of each cell held weakly that died since the last time: a weak
    /// table drops its entry, a `WeakRef` its target, and a `FinalizationRegistry` without a
    /// cleanup job waiting gets one. Runs no script: a callback runs only as that job.
    pub(crate) fn forget_the_dead(&mut self) {
        while self.heap.has_died() {
            for id in self.heap.take_died() {
                let Some(holders) = self.weak_holders.remove(&id) else {
                    continue;
                };
                self.holder_room.count -= holders.list.len() as u64;
                for holder in holders.list.iter().filter_map(Weak::upgrade) {
                    let Some(object) = self.heap.payload_mut::<JsObject>(&holder) else {
                        continue;
                    };
                    let cleanup = match object.class_mut() {
                        Class::WeakMap(table) | Class::WeakSet(table) => {
                            table.forget(id);
                            false
                        }
                        Class::WeakRef(target) => {
                            if target
                                .as_ref()
                                .as_ref()
                                .is_some_and(|weak| !weak.is_alive())
                            {
                                **target = None;
                            }
                            false
                        }
                        Class::FinalizationRegistry(registry) => registry.target_died(id),
                        _ => false,
                    };
                    if let Some(object) = holder.to_ref::<JsObject>() {
                        self.heap.reaccount(&object);
                    }
                    if cleanup {
                        self.enqueue(Job::Cleanup(holder));
                    }
                }
            }
        }
    }

    /// The table of the `WeakMap` (or with `set` the `WeakSet`) `value`, or a `TypeError`
    /// naming `method`.
    fn weak_table<'a>(
        &'a mut self,
        value: &'a Value,
        set: bool,
        method: &str,
    ) -> Result<&'a mut WeakTable, Exception> {
        let found = match self.heap.payload::<JsObject>(value).map(JsObject::class) {
            Some(Class::WeakMap(_)) => !set,
            Some(Class::WeakSet(_)) => set,
            _ => false,
        };
        if !found {
            let which = if set { "WeakSet" } else { "WeakMap" };
            let message = format!("{which}.prototype.{method} needs a {which} as its this");
            return Err(self.type_error(&message));
        }
        match self
            .heap
            .payload_mut::<JsObject>(value)
            .map(JsObject::class_mut)
        {
            Some(Class::WeakMap(table) | Class::WeakSet(table)) => Ok(table),
            _ => unreachable!("checked above"),
        }
    }

    /// Sets `key`'s value in the weak table of `this`.
    fn weak_set(
        &mut self,
        this: &Value,
        key: &Value,
        value: Value,
        set: bool,
    ) -> Result<(), Exception> {
        let method = if set { "add" } else { "set" };
        self.weak_table(this, set, method)?;
        if !can_be_held_weakly(self, key) {
            let message = match set {
                true => "a WeakSet's value must be an object or a symbol not in the registry",
                false => "a WeakMap's key must be an object or a symbol not in the registry",
            };
            return Err(self.type_error(message));
        }
        let id = Heap::id(key).expect("a key held weakly is a cell");
        let exists = self
            .weak_table(this, set, method)?
            .entries
            .contains_key(&id);
        let entry = match exists {
            true => None,
            false => Some(self.hold_weakly(key, this)?),
        };
        let table = self.weak_table(this, set, method)?;
        match entry {
            Some(weak) => {
                table.entries.insert(id, (weak, value));
                table.most = table.most.max(table.entries.len());
            }
            None => {
                if let Some(entry) = table.entries.get_mut(&id) {
                    entry.1 = value;
                }
            }
        }
        if let Some(object) = this.to_ref::<JsObject>() {
            self.heap.reaccount(&object);
        }
        Ok(())
    }

    /// The value of `key` in the weak table of `this`, if it has one.
    fn weak_get(
        &mut self,
        this: &Value,
        key: &Value,
        set: bool,
        method: &str,
    ) -> Result<Option<Value>, Exception> {
        let id = Heap::id(key);
        let table = self.weak_table(this, set, method)?;
        let entry = id.and_then(|id| table.entries.get(&id));
        Ok(entry
            .filter(|(weak, _)| weak.is_alive())
            .map(|(_, value)| value.clone()))
    }
}

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    for set in [false, true] {
        let prototype = rt.object_with_proto(&object_prototype);
        let (name, intrinsic, prototype_intrinsic) = match set {
            false => ("WeakMap", Intrinsic::WeakMap, Intrinsic::WeakMapPrototype),
            true => ("WeakSet", Intrinsic::WeakSet, Intrinsic::WeakSetPrototype),
        };
        rt.set_intrinsic(prototype_intrinsic, prototype.clone().into());
        let construct = if set { construct_set } else { construct_map };
        let constructor =
            rt.native_constructor(name, 0, constructor_call, construct, Value::UNDEFINED);
        rt.set_intrinsic(intrinsic, constructor.clone().into());
        match set {
            false => rt.methods(
                &prototype,
                &[
                    ("set", 2, map_set),
                    ("get", 1, map_get),
                    ("has", 1, map_has),
                    ("delete", 1, map_delete),
                ],
            ),
            true => rt.methods(
                &prototype,
                &[
                    ("add", 1, set_add),
                    ("has", 1, set_has),
                    ("delete", 1, set_delete),
                ],
            ),
        }
        super::iterator::to_string_tag(rt, &prototype, name);
        rt.link(&constructor, &prototype);
    }
}

fn constructor_call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call
        .rt
        .type_error("WeakMap and WeakSet must be called with new"))
}

fn construct_map(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let map = made(
        call,
        Intrinsic::WeakMapPrototype,
        Class::WeakMap(Box::default()),
    )?;
    add_from(call.rt, &map, &arg(args, 0), "set", true)?;
    Ok(map)
}

fn construct_set(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let set = made(
        call,
        Intrinsic::WeakSetPrototype,
        Class::WeakSet(Box::default()),
    )?;
    add_from(call.rt, &set, &arg(args, 0), "add", false)?;
    Ok(set)
}

fn map_set(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    call.rt
        .weak_set(&this, &arg(args, 0), arg(args, 1), false)?;
    Ok(this)
}

fn map_get(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let found = call.rt.weak_get(&this, &arg(args, 0), false, "get")?;
    Ok(found.unwrap_or(Value::UNDEFINED))
}

fn map_has(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let found = call.rt.weak_get(&this, &arg(args, 0), false, "has")?;
    Ok(Value::boolean(found.is_some()))
}

/// Deletes `key`'s entry from the weak table of `this`; whether it had one.
fn weak_delete(rt: &mut Runtime, this: &Value, key: &Value, set: bool) -> Completion {
    let id = Heap::id(key);
    let table = rt.weak_table(this, set, "delete")?;
    let removed = id.and_then(|id| table.entries.remove(&id));
    let deleted = removed.is_some_and(|(weak, _)| weak.is_alive());
    if let Some(object) = this.to_ref::<JsObject>() {
        rt.heap.reaccount(&object);
    }
    Ok(Value::boolean(deleted))
}

fn map_delete(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    weak_delete(call.rt, &this, &arg(args, 0), false)
}

fn set_add(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    call.rt
        .weak_set(&this, &arg(args, 0), Value::UNDEFINED, true)?;
    Ok(this)
}

fn set_has(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let found = call.rt.weak_get(&this, &arg(args, 0), true, "has")?;
    Ok(Value::boolean(found.is_some()))
}

fn set_delete(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    weak_delete(call.rt, &this, &arg(args, 0), true)
}
