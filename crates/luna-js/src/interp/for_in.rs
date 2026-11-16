//! What a `for…in` loop walks: ECMA-262's EnumerateObjectProperties, in the steps official
//! QuickJS takes, which a proxy's traps see: an object's string keys and whether each is
//! enumerable are read when the walk reaches it; the prototype chain is walked only when
//! one of its objects has an enumerable key; and each key is looked up again just before it
//! is visited, so that one deleted since is not.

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
    /// The string keys `object` had when the walk reached it, and whether each was
    /// enumerable.
    keys: Vec<(Name, bool)>,
    /// Which of `keys` is next.
    next: usize,
    /// The keys of the objects the walk is done with, enumerable or not: a prototype's key
    /// of the same name is not visited.
    visited: AtomMap<Name>,
    /// Whether the walk has gone past the object the loop is over.
    in_chain: bool,
}

impl Accounted for ForIn {
    const SIZE: u64 = 112;

    fn extra(&self) -> u64 {
        size_of::<(Name, bool)>() as u64 * self.keys.len() as u64 + 32 * self.visited.len() as u64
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

    /// The string keys of `object`, in the order of `[[OwnPropertyKeys]]`, and whether each
    /// is enumerable.
    fn string_keys(&mut self, object: &Value) -> Result<Vec<(Name, bool)>, Exception> {
        let object = object.to_ref::<JsObject>().expect("an object");
        let mut keys = self.own_property_keys(&object)?;
        keys.retain(|key| !matches!(self.atoms.key(key.atom()), Key::Symbol(_)));
        // The list is counted while it is made, beside the keys it is made from.
        let _room = self.room(size_of::<(Name, bool)>() as u64 * keys.len() as u64)?;
        let mut listed = Vec::with_capacity(keys.len());
        for key in keys {
            self.charge(1)?;
            let own = self.get_own_property(&object, key.atom())?;
            let enumerable = own.is_some_and(|own| own.enumerable == Some(true));
            listed.push((key, enumerable));
        }
        Ok(listed)
    }

    /// Whether an object of the prototype chain above `object` has an enumerable string key.
    fn chain_has_enumerable(&mut self, object: &Value) -> Result<bool, Exception> {
        let mut object = object.clone();
        loop {
            self.charge(1)?;
            let current = object.to_ref::<JsObject>().expect("an object");
            object = self.get_prototype_of(&current)?;
            if object.is_null() {
                return Ok(false);
            }
            if self
                .string_keys(&object)?
                .iter()
                .any(|(_, enumerable)| *enumerable)
            {
                return Ok(true);
            }
        }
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
            in_chain: false,
        };
        Ok(self.heap.alloc(walk).into())
    }

    /// The next key of the walk: a property the object still has, enumerable when the walk
    /// reached it, that no object before it in the prototype chain had under the same name.
    pub(crate) fn for_in_next(&mut self, walk: &Value) -> Result<Option<JsString>, Exception> {
        let walk = walk.to_ref::<ForIn>().expect("a for-in loop's walk");
        loop {
            let state = self.heap.get(&walk);
            let (object, in_chain) = (state.object.clone(), state.in_chain);
            let Some((key, enumerable)) = state.keys.get(state.next).cloned() else {
                // The keys of this object are done: its prototype's are next.
                let Some(current) = object.to_ref::<JsObject>() else {
                    return Ok(None);
                };
                if !in_chain {
                    if !self.chain_has_enumerable(&object)? {
                        return Ok(None);
                    }
                    // Every name the first object had hides the prototypes'.
                    let state = self.heap.get_mut(&walk);
                    state.in_chain = true;
                    for (key, _) in &state.keys {
                        state.visited.insert(key.atom(), key.clone());
                    }
                }
                self.charge(1)?;
                let proto = self.get_prototype_of(&current)?;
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
            if in_chain {
                if self.heap.get(&walk).visited.contains_key(&key.atom()) {
                    continue;
                }
                // Every name this object had when the walk reached it hides the
                // prototype's, also one deleted since.
                self.heap
                    .get_mut(&walk)
                    .visited
                    .insert(key.atom(), key.clone());
                self.heap.reaccount(&walk);
            }
            if !enumerable {
                continue;
            }
            // A key deleted since the walk reached its object is not visited.
            let object = object.to_ref::<JsObject>().expect("an object has keys");
            if self.get_own_property(&object, key.atom())?.is_some() {
                return Ok(Some(self.key_string(&key)));
            }
        }
    }
}
