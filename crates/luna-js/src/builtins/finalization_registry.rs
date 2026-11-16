//! `FinalizationRegistry` (ECMA-262 26.2): cells of a target held weakly, a held value held
//! strongly and an unregister token held weakly. When a target dies, the runtime queues one
//! cleanup job for its registry, which calls the callback with the held value of each cell
//! whose target is gone, in the order they were registered. A registry that dies first
//! queues nothing.

use std::collections::HashMap;

use super::arg;
use super::map::made;
use super::weak::can_be_held_weakly;
use crate::heap::{Heap, Tracer, Value, Weak};
use crate::job::Job;
use crate::object::{Call, Class, Completion, JsObject, same_value};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};

/// A registry's callback and its cells in the order they were registered, a cell `None`
/// once it is unregistered or cleaned up; the positions of the cells by their target's id
/// and by their token's; the ids of the targets that died since the last cleanup, and the
/// positions of cells a cleanup has still to call the callback for; and whether a cleanup
/// job for it waits.
pub struct Registry {
    callback: Value,
    cells: Vec<Option<Cell>>,
    live: usize,
    by_target: HashMap<usize, Vec<u32>>,
    by_token: HashMap<usize, Vec<u32>>,
    died: Vec<usize>,
    due: Vec<u32>,
    queued: bool,
}

/// One `register` call's record.
struct Cell {
    target: Weak,
    held: Value,
    token: Option<Weak>,
}

impl Registry {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.callback);
        for cell in self.cells.iter().flatten() {
            tracer.value(&cell.held);
        }
    }

    pub(crate) fn accounted(&self) -> u64 {
        // Each position is in at most one list of each index.
        let index = |map: &HashMap<usize, Vec<u32>>| {
            (map.capacity() * (size_of::<(usize, Vec<u32>)>() + 4)) as u64
        };
        (self.cells.capacity() * (size_of::<Option<Cell>>() + 8)) as u64
            + index(&self.by_target)
            + index(&self.by_token)
            + 8 * self.died.capacity() as u64
            + 4 * self.due.capacity() as u64
    }

    /// Records that the target `id` died, and asks for a cleanup job when none waits;
    /// whether one is to be queued.
    pub(crate) fn target_died(&mut self, id: usize) -> bool {
        self.died.push(id);
        !std::mem::replace(&mut self.queued, true)
    }

    /// Takes the cell at `position` away.
    fn remove(&mut self, position: u32) -> Option<Cell> {
        let cell = self.cells.get_mut(position as usize)?.take();
        self.live -= usize::from(cell.is_some());
        cell
    }

    /// Moves the cells together once more than half the list are gaps, renumbering the
    /// indices; the work is a unit a cell.
    fn compact(&mut self) -> u64 {
        let gaps = self.cells.len() - self.live;
        if gaps <= 64 || gaps <= self.live || !self.due.is_empty() {
            return 0;
        }
        let work = self.cells.len() as u64;
        let cells = std::mem::take(&mut self.cells);
        self.cells = cells.into_iter().flatten().map(Some).collect();
        self.by_target.clear();
        self.by_token.clear();
        for (position, cell) in (0..).zip(self.cells.iter().flatten()) {
            self.by_target
                .entry(cell.target.id())
                .or_default()
                .push(position);
            if let Some(token) = cell.token.as_ref().filter(|token| token.is_alive()) {
                self.by_token.entry(token.id()).or_default().push(position);
            }
        }
        work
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
    /// whose target died, in the order they were registered, a unit of fuel a cell. A
    /// callback that throws ends the job, and another is queued for the cells it did not
    /// reach.
    pub(crate) fn cleanup(&mut self, registry: &Value) -> Result<(), Exception> {
        let (callback, due) = {
            let state = self.registry(registry, "cleanup")?;
            state.queued = false;
            let mut due = std::mem::take(&mut state.due);
            for id in std::mem::take(&mut state.died) {
                due.extend(state.by_target.remove(&id).unwrap_or_default());
            }
            due.sort_unstable();
            due.dedup();
            (state.callback.clone(), due)
        };
        self.charge(due.len() as u64)?;
        // The positions the job holds while the callbacks run stay counted.
        let _room = self.room(Room::VALUE * due.len() as u64)?;
        for (at, &position) in due.iter().enumerate() {
            let state = self.registry(registry, "cleanup")?;
            let cell = match state.cells.get(position as usize) {
                Some(Some(cell)) if !cell.target.is_alive() => state.remove(position),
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

    /// Compacts the registry `value` when it is to be, and counts it again.
    fn registry_changed(&mut self, value: &Value) {
        let work = match self.registry(value, "cleanup") {
            Ok(registry) => registry.compact(),
            Err(_) => 0,
        };
        self.owed += work;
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
        cells: Vec::new(),
        live: 0,
        by_target: HashMap::new(),
        by_token: HashMap::new(),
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
    let position = u32::try_from(registry.cells.len()).expect("fewer than 2^32 cells");
    registry
        .by_target
        .entry(target.id())
        .or_default()
        .push(position);
    if let Some(token) = &token {
        registry
            .by_token
            .entry(token.id())
            .or_default()
            .push(position);
    }
    registry.cells.push(Some(Cell {
        target,
        held,
        token,
    }));
    registry.live += 1;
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
    let positions = registry.by_token.remove(&id).unwrap_or_default();
    rt.charge(positions.len() as u64)?;
    let registry = rt.registry(&this, "unregister")?;
    let mut removed = false;
    for position in positions {
        // A position of a dead token's may name a cell of a newer token with its id.
        let same = |cell: &Cell| {
            cell.token
                .as_ref()
                .is_some_and(|weak| weak.is_alive() && weak.id() == id)
        };
        if let Some(Some(cell)) = registry.cells.get(position as usize)
            && same(cell)
        {
            registry.remove(position);
            removed = true;
        }
    }
    rt.registry_changed(&this);
    Ok(Value::boolean(removed))
}
