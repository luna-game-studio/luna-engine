//! `FinalizationRegistry` (ECMA-262 26.2): cells of a target held weakly, a held value held
//! strongly and an unregister token held weakly. When a target dies, the runtime queues one
//! cleanup job for its registry, which calls the callback with the held value of each cell
//! whose target is gone, in the order they were registered. A registry that dies first
//! queues nothing.

use super::arg;
use super::map::made;
use super::weak::can_be_held_weakly;
use crate::heap::{Heap, Tracer, Value, Weak};
use crate::object::{Call, Class, Completion, JsObject, same_value};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

/// A registry's callback, its cells, and whether a cleanup job for it waits.
pub struct Registry {
    callback: Value,
    cells: Vec<Cell>,
    queued: bool,
}

/// One `register` call's record.
struct Cell {
    target: Weak,
    held: Value,
    token: Option<Weak>,
}

/// The bytes a cell is counted as.
const CELL_BYTES: u64 = 48;

impl Registry {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.callback);
        for cell in &self.cells {
            tracer.value(&cell.held);
        }
    }

    pub(crate) fn accounted(&self) -> u64 {
        16 + CELL_BYTES * self.cells.len() as u64
    }

    /// Asks for a cleanup job when none waits; whether one is to be queued.
    pub(crate) fn wants_cleanup(&mut self) -> bool {
        !std::mem::replace(&mut self.queued, true)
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
    /// whose target died, in the order they were registered. A callback that throws ends
    /// the job; the cells it did not reach wait for the next.
    pub(crate) fn cleanup(&mut self, registry: &Value) -> Result<(), Exception> {
        let (callback, mut dead) = {
            let state = self.registry(registry, "cleanup")?;
            state.queued = false;
            let cells = std::mem::take(&mut state.cells);
            let (dead, alive): (Vec<_>, Vec<_>) =
                cells.into_iter().partition(|cell| !cell.target.is_alive());
            state.cells = alive;
            (state.callback.clone(), dead.into_iter())
        };
        self.charge(dead.len() as u64)?;
        // The cells the job holds while the callbacks run stay counted.
        let _room = self.room(CELL_BYTES * dead.len() as u64)?;
        if let Some(object) = registry.to_ref::<JsObject>() {
            self.heap.reaccount(&object);
        }
        while let Some(cell) = dead.next() {
            if let Err(thrown) = self.call(&callback, &Value::UNDEFINED, &[cell.held]) {
                let state = self.registry(registry, "cleanup")?;
                let rest: Vec<Cell> = dead.chain(std::mem::take(&mut state.cells)).collect();
                state.cells = rest;
                if let Some(object) = registry.to_ref::<JsObject>() {
                    self.heap.reaccount(&object);
                }
                return Err(thrown);
            }
        }
        Ok(())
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
    let target = rt.hold_weakly(&target, &this);
    let cell = Cell {
        target,
        held,
        token,
    };
    rt.registry(&this, "register")?.cells.push(cell);
    if let Some(object) = this.to_ref::<JsObject>() {
        rt.heap.reaccount(&object);
    }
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
    let id = Heap::id(&token);
    let state = rt.registry(&this, "unregister")?;
    let before = state.cells.len();
    rt.charge(before as u64)?;
    let state = rt.registry(&this, "unregister")?;
    state.cells.retain(|cell| {
        cell.token
            .as_ref()
            .is_none_or(|weak| !weak.is_alive() || Some(weak.id()) != id)
    });
    let removed = state.cells.len() != before;
    if let Some(object) = this.to_ref::<JsObject>() {
        rt.heap.reaccount(&object);
    }
    Ok(Value::boolean(removed))
}
