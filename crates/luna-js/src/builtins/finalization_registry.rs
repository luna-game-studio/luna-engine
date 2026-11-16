//! `FinalizationRegistry` (ECMA-262 26.2): cells of a target held weakly, a held value held
//! strongly and an unregister token held weakly. When a target dies, the runtime queues one
//! cleanup job for its registry, which calls the callback with the held value of each cell
//! whose target is gone, in the order they were registered. A registry that dies first
//! queues nothing.

use std::collections::{BTreeMap, HashMap};

use super::arg;
use super::map::made;
use super::weak::can_be_held_weakly;
use crate::heap::{Heap, Tracer, Value, Weak};
use crate::job::Job;
use crate::object::{Call, Class, Completion, JsObject, same_value};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};

/// A registry's callback and its cells by number, numbered in the order they were
/// registered and never renumbered, so a cleanup's numbers stay right whatever its
/// callbacks register or unregister; the numbers of the cells by their target's id and by
/// their token's; the ids of the targets that died since the last cleanup, and the numbers
/// of cells a cleanup has still to call the callback for; and whether a cleanup job for it
/// waits.
pub struct Registry {
    callback: Value,
    cells: BTreeMap<u64, Cell>,
    next: u64,
    by_target: HashMap<usize, Listed>,
    by_token: HashMap<usize, Listed>,
    /// How many numbers the two indices list.
    listed: usize,
    died: Vec<usize>,
    due: Vec<u64>,
    queued: bool,
}

/// One `register` call's record.
struct Cell {
    target: Weak,
    held: Value,
    token: Option<Weak>,
}

/// The numbers of the cells of one target or token, some of cells gone since, and how many
/// there were the last time those were taken out.
#[derive(Default)]
struct Listed {
    numbers: Vec<u64>,
    pruned: usize,
}

/// What a registry counts for each cell (its entry and its share of the tree's nodes), each
/// target or token it indexes, and each number an index lists: fixed sizes, so that the
/// count is the same in every run of a script.
const CELL_BYTES: u64 = 96;
const KEY_BYTES: u64 = 96;
const NUMBER_BYTES: u64 = 16;

impl Registry {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.callback);
        for cell in self.cells.values() {
            tracer.value(&cell.held);
        }
    }

    pub(crate) fn accounted(&self) -> u64 {
        let keys = (self.by_target.len() + self.by_token.len()) as u64;
        CELL_BYTES * self.cells.len() as u64
            + KEY_BYTES * keys
            + NUMBER_BYTES * self.listed as u64
            + 8 * self.died.capacity() as u64
            + 8 * self.due.capacity() as u64
    }

    /// Records that the target `id` died, and asks for a cleanup job when none waits;
    /// whether one is to be queued.
    pub(crate) fn target_died(&mut self, id: usize) -> bool {
        self.died.push(id);
        !std::mem::replace(&mut self.queued, true)
    }

    /// Lists `number` under `id` in the index `by_token` or the targets', taking out the
    /// numbers of cells gone each time the list doubles; the numbers walked.
    fn list(&mut self, token: bool, id: usize, number: u64) -> u64 {
        let cells = &self.cells;
        let index = if token {
            &mut self.by_token
        } else {
            &mut self.by_target
        };
        let listed = index.entry(id).or_default();
        let mut walked = 0;
        if listed.numbers.len() >= 2 * listed.pruned.max(8) {
            walked = listed.numbers.len();
            listed.numbers.retain(|number| {
                cells.get(number).is_some_and(|cell| match token {
                    true => cell
                        .token
                        .as_ref()
                        .is_some_and(|weak| weak.is_alive() && weak.id() == id),
                    false => cell.target.id() == id,
                })
            });
            listed.pruned = listed.numbers.len();
            self.listed -= walked - listed.pruned;
        }
        listed.numbers.push(number);
        self.listed += 1;
        walked as u64
    }

    /// Takes the numbers of the cells whose target `id` died out of the index of targets;
    /// those of a newer target that took the id stay. The numbers walked.
    fn take_dead(&mut self, id: usize, due: &mut Vec<u64>) -> u64 {
        let Some(listed) = self.by_target.remove(&id) else {
            return 0;
        };
        let walked = listed.numbers.len();
        self.listed -= walked;
        let mut kept = Vec::new();
        for number in listed.numbers {
            match self.cells.get(&number) {
                Some(cell) if cell.target.id() != id => {}
                Some(cell) if cell.target.is_alive() => kept.push(number),
                Some(_) => due.push(number),
                None => {}
            }
        }
        if !kept.is_empty() {
            self.listed += kept.len();
            let pruned = kept.len();
            self.by_target.insert(
                id,
                Listed {
                    numbers: kept,
                    pruned,
                },
            );
        }
        walked as u64
    }
}

impl Runtime {
    /// The registry `value`, or a `TypeError` naming `method`.
    fn registry<'a>(
        &'a mut self,
        value: &'a Value,
        method: &str,
    ) -> Result<&'a mut Registry, Exception> {
        if !matches!(
            self.heap.payload::<JsObject>(value).map(JsObject::class),
            Some(Class::FinalizationRegistry(_))
        ) {
            let message = format!(
                "FinalizationRegistry.prototype.{method} needs a FinalizationRegistry as its this"
            );
            return Err(self.type_error(&message));
        }
        match self
            .heap
            .payload_mut::<JsObject>(value)
            .map(JsObject::class_mut)
        {
            Some(Class::FinalizationRegistry(registry)) => Ok(registry),
            _ => unreachable!("checked above"),
        }
    }

    /// A cleanup job of `registry`: calls its callback with the held value of each cell
    /// whose target died, in the order they were registered, a unit of fuel a cell and a
    /// number walked. A callback that throws ends the job, and another is queued for the
    /// cells it did not reach.
    pub(crate) fn cleanup(&mut self, registry: &Value) -> Result<(), Exception> {
        let (callback, due, walked) = {
            let state = self.registry(registry, "cleanup")?;
            state.queued = false;
            let mut due = std::mem::take(&mut state.due);
            let mut walked = 0;
            for id in std::mem::take(&mut state.died) {
                walked += state.take_dead(id, &mut due);
            }
            due.sort_unstable();
            due.dedup();
            (state.callback.clone(), due, walked)
        };
        self.charge(walked.max(due.len() as u64))?;
        // The numbers the job holds while the callbacks run stay counted.
        let _room = self.room(Room::VALUE * due.len() as u64)?;
        for (at, &number) in due.iter().enumerate() {
            let state = self.registry(registry, "cleanup")?;
            let cell = match state.cells.get(&number) {
                Some(cell) if !cell.target.is_alive() => state.cells.remove(&number),
                _ => None,
            };
            let Some(cell) = cell else {
                continue;
            };
            if let Err(thrown) = self.call(&callback, &Value::UNDEFINED, &[cell.held]) {
                let rest = &due[at + 1..];
                let state = self.registry(registry, "cleanup")?;
                state.due.extend_from_slice(rest);
                if !rest.is_empty() && !std::mem::replace(&mut state.queued, true) {
                    self.enqueue(Job::Cleanup(registry.clone()));
                }
                self.registry_changed(registry);
                return Err(thrown);
            }
        }
        self.registry_changed(registry);
        Ok(())
    }

    /// Counts the registry `value` again.
    fn registry_changed(&mut self, value: &Value) {
        if let Some(object) = value.to_ref::<JsObject>() {
            self.heap.reaccount(&object);
        }
    }
}

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(
        Intrinsic::FinalizationRegistryPrototype,
        prototype.clone().into(),
    );
    let constructor =
        rt.native_constructor("FinalizationRegistry", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::FinalizationRegistry, constructor.clone().into());
    rt.methods(
        &prototype,
        &[("register", 2, register), ("unregister", 1, unregister)],
    );
    super::iterator::to_string_tag(rt, &prototype, "FinalizationRegistry");
    rt.link(&constructor, &prototype);
}

fn call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call
        .rt
        .type_error("FinalizationRegistry must be called with new"))
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let callback = arg(args, 0);
    if !call.rt.is_callable(&callback) {
        return Err(call
            .rt
            .type_error("a FinalizationRegistry's cleanup callback must be a function"));
    }
    let registry = Registry {
        callback,
        cells: BTreeMap::new(),
        next: 0,
        by_target: HashMap::new(),
        by_token: HashMap::new(),
        listed: 0,
        died: Vec::new(),
        due: Vec::new(),
        queued: false,
    };
    made(
        call,
        Intrinsic::FinalizationRegistryPrototype,
        Class::FinalizationRegistry(Box::new(registry)),
    )
}

fn register(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (target, held, token) = (arg(args, 0), arg(args, 1), arg(args, 2));
    rt.registry(&this, "register")?;
    if !can_be_held_weakly(rt, &target) {
        let message = "a registered target must be an object or a symbol not in the registry";
        return Err(rt.type_error(message));
    }
    if same_value(&target, &held) {
        return Err(rt.type_error("a registered target cannot be its own held value"));
    }
    let token = match can_be_held_weakly(rt, &token) {
        true => rt.heap.downgrade(&token),
        false if token.is_undefined() => None,
        false => {
            let message = "an unregister token must be an object or a symbol not in the registry";
            return Err(rt.type_error(message));
        }
    };
    let target = rt.hold_weakly(&target, &this)?;
    let registry = rt.registry(&this, "register")?;
    let number = registry.next;
    registry.next += 1;
    let mut walked = registry.list(false, target.id(), number);
    if let Some(token) = &token {
        walked += registry.list(true, token.id(), number);
    }
    registry.cells.insert(
        number,
        Cell {
            target,
            held,
            token,
        },
    );
    rt.owed += walked;
    rt.registry_changed(&this);
    Ok(Value::UNDEFINED)
}

fn unregister(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let token = arg(args, 0);
    rt.registry(&this, "unregister")?;
    if !can_be_held_weakly(rt, &token) {
        let message = "an unregister token must be an object or a symbol not in the registry";
        return Err(rt.type_error(message));
    }
    let id = Heap::id(&token).expect("a token is a cell");
    let registry = rt.registry(&this, "unregister")?;
    let count = registry
        .by_token
        .get(&id)
        .map_or(0, |listed| listed.numbers.len());
    rt.charge(count as u64)?;
    let registry = rt.registry(&this, "unregister")?;
    let numbers = registry.by_token.remove(&id).unwrap_or_default().numbers;
    registry.listed -= numbers.len();
    let mut removed = false;
    for number in numbers {
        // A dead token's number may stand beside a newer token that took its id.
        let same = |cell: &Cell| {
            cell.token
                .as_ref()
                .is_some_and(|weak| weak.is_alive() && weak.id() == id)
        };
        if registry.cells.get(&number).is_some_and(same) {
            registry.cells.remove(&number);
            removed = true;
        }
    }
    rt.registry_changed(&this);
    Ok(Value::boolean(removed))
}
