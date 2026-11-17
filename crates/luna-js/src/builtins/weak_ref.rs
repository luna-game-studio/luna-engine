//! `WeakRef` (ECMA-262 26.1), and the runtime's kept objects (KeepDuringJob): a target
//! made into or read from a weak reference stays alive until the job that did so ends.

use std::collections::HashSet;

use super::arg;
use super::map::made;
use super::weak::can_be_held_weakly;
use crate::heap::{Heap, Ref, Value};
use crate::object::{Call, Class, Completion, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};

/// The objects kept alive until the current job ends, each once, in the order they were
/// first kept, so that they are let go in the same order in every run.
#[derive(Default)]
pub(crate) struct Kept {
    values: Vec<Value>,
    ids: HashSet<usize>,
    room: Option<Ref<Room>>,
}

impl Kept {
    /// Whether nothing is kept.
    pub(crate) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

impl Runtime {
    /// ECMA-262's AddToKeptObjects.
    fn keep(&mut self, value: &Value) -> Result<(), Exception> {
        let id = Heap::id(value).expect("what is held weakly is a cell");
        if self.kept.ids.contains(&id) {
            return Ok(());
        }
        // Four values' room an object: the list and the set of ids, each as it grows.
        let mut room = self.kept.room.take();
        self.room_for(&mut room, 4 * (self.kept.values.len() as u64 + 1))?;
        self.kept.room = room;
        self.kept.ids.insert(id);
        self.kept.values.push(value.clone());
        Ok(())
    }

    /// ECMA-262's ClearKeptObjects: what the job kept may die now.
    pub(crate) fn clear_kept(&mut self) {
        let kept = std::mem::take(&mut self.kept);
        drop(kept.values);
    }
}

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::WeakRefPrototype, prototype.clone().into());
    let constructor = rt.native_constructor("WeakRef", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::WeakRef, constructor.clone().into());
    rt.methods(&prototype, &[("deref", 0, deref)]);
    super::iterator::to_string_tag(rt, &prototype, "WeakRef");
    rt.link(&constructor, &prototype);
}

fn call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("WeakRef must be called with new"))
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let target = arg(args, 0);
    if !can_be_held_weakly(call.rt, &target) {
        let message = "a WeakRef's target must be an object or a symbol not in the registry";
        return Err(call.rt.type_error(message));
    }
    let made = made(
        call,
        Intrinsic::WeakRefPrototype,
        Class::WeakRef(Box::new(None)),
    )?;
    let rt = &mut *call.rt;
    let weak = rt.hold_weakly(&target, &made)?;
    if let Some(Class::WeakRef(slot)) = rt
        .heap
        .payload_mut::<JsObject>(&made)
        .map(JsObject::class_mut)
    {
        **slot = Some(weak);
    }
    rt.keep(&target)?;
    Ok(made)
}

fn deref(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let target = match rt.heap.payload::<JsObject>(&this).map(JsObject::class) {
        Some(Class::WeakRef(slot)) => slot.as_ref().as_ref().and_then(|weak| weak.upgrade()),
        _ => return Err(rt.type_error("WeakRef.prototype.deref needs a WeakRef as its this")),
    };
    match target {
        Some(target) => {
            rt.keep(&target)?;
            Ok(target)
        }
        None => Ok(Value::UNDEFINED),
    }
}
