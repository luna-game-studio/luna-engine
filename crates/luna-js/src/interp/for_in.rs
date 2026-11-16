//! What a `for…in` loop walks: ECMA-262's EnumerateObjectProperties for objects whose keys
//! are read without running code.

use crate::atom::{Key, Name};
use crate::heap::{Accounted, Kind, References, Trace, Tracer, Value};
use crate::object::JsObject;
use crate::runtime::{Exception, Runtime};
use crate::shape::AtomMap;
use crate::string::JsString;

/// The walk of one loop.
pub(crate) struct ForIn {
    /// The object whose own keys are being visited: the one the loop is over, then each of
    /// its prototypes. `undefined` when the loop is over `null` or `undefined`.
    object: Value,
    /// The string keys `object` had when the walk reached it.
    keys: Vec<Name>,
    /// Which of `keys` is next.
    next: usize,
    /// The keys of the objects the walk is done with, enumerable or not: a prototype's key
    /// of the same name is not visited.
    visited: AtomMap<Name>,
}

impl Accounted for ForIn {
    const SIZE: u64 = 104;

    fn extra(&self) -> u64 {
        16 * self.keys.len() as u64 + 32 * self.visited.len() as u64
    }
}

impl Trace for ForIn {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.object);
    }
}

impl Runtime {
    /// The string a property key that is not a symbol reads as.
    pub(crate) fn key_string(&mut self, key: &Name) -> JsString {
        match self.atoms.key(key.atom()) {
            Key::Index(index) => self.string(&index.to_string()),
            Key::String(string) => string.clone(),
            Key::Symbol(_) => panic!("a symbol is not a string"),
        }
    }

    /// The string keys of `object`, in the order of `[[OwnPropertyKeys]]`.
    fn string_keys(&mut self, object: &Value) -> Result<Vec<Name>, Exception> {
        let object = object.to_ref::<JsObject>().expect("an object");
        let mut keys = self.own_property_keys(&object)?;
        keys.retain(|key| !matches!(self.atoms.key(key.atom()), Key::Symbol(_)));
        Ok(keys.into_vec())
    }

    /// Starts the walk of a `for…in` loop over `value`.
    pub(crate) fn for_in_start(&mut self, value: &Value) -> Result<Value, Exception> {
        let (object, keys) = match value.is_undefined() || value.is_null() {
            true => (Value::UNDEFINED, Vec::new()),
            false => {
                let object = self.to_object(value)?.into();
                let keys = self.string_keys(&object)?;
                (object, keys)
            }
        };
        let walk = ForIn {
            object,
            keys,
            next: 0,
            visited: AtomMap::default(),
        };
        Ok(self.heap.alloc(walk).into())
    }

    /// The next key of the walk: an enumerable property the object still has, that no
    /// object before it in the prototype chain had under the same name.
    pub(crate) fn for_in_next(&mut self, walk: &Value) -> Result<Option<JsString>, Exception> {
        let walk = walk.to_ref::<ForIn>().expect("a for-in loop's walk");
        loop {
            let state = self.heap.get(&walk);
            let object = state.object.clone();
            let Some(key) = state.keys.get(state.next).cloned() else {
                // The keys of this object are done: its prototype's are next.
                let Some(object) = object.to_ref::<JsObject>() else {
                    return Ok(None);
                };
                self.charge(1)?;
                let proto = self.get_prototype_of(&object)?;
                if proto.is_null() {
                    return Ok(None);
                }
                let keys = self.string_keys(&proto)?;
                let state = self.heap.get_mut(&walk);
                (state.object, state.keys, state.next) = (proto, keys, 0);
                self.heap.reaccount(&walk);
                continue;
            };
            self.heap.get_mut(&walk).next += 1;
            if self.heap.get(&walk).visited.contains_key(&key.atom()) {
                continue;
            }
            // Every name this object had when the walk reached it hides the prototype's, also
            // one deleted since.
            self.heap
                .get_mut(&walk)
                .visited
                .insert(key.atom(), key.clone());
            self.heap.reaccount(&walk);
            let object = object.to_ref::<JsObject>().expect("an object has keys");
            // A key deleted since the walk reached its object is not visited.
            let Some(own) = self.get_own_property(&object, key.atom())? else {
                continue;
            };
            if own.enumerable == Some(true) {
                return Ok(Some(self.key_string(&key)));
            }
        }
    }
}
