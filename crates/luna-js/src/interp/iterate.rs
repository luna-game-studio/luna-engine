//! ECMA-262's iteration protocol: getting an iterator, stepping it, and closing it on an early
//! exit. What `for…of`, spread, array destructuring and `yield*` run on.

use crate::atom::{Atom, Name};
use crate::heap::{Ref, Value};
use crate::object::{Descriptor, Flags, JsObject};
use crate::runtime::{Exception, Room, Runtime};

impl Runtime {
    /// The name of a property key the engine reads often, interned once per runtime.
    pub(crate) fn word(&mut self, text: &'static str) -> Name {
        if let Some((_, name)) = self.words.iter().find(|(word, _)| *word == text) {
            return name.clone();
        }
        let name = self.name(text);
        self.words.push((text, name.clone()));
        name
    }

    /// ECMA-262's GetMethod: the function the property `atom` of `value` holds, or `None`
    /// when it holds `undefined` or `null`.
    pub(crate) fn get_method(
        &mut self,
        value: &Value,
        atom: Atom,
    ) -> Result<Option<Value>, Exception> {
        let method = self.get_v(value, atom)?;
        if method.is_undefined() || method.is_null() {
            return Ok(None);
        }
        if !self.is_callable(&method) {
            let message = format!("'{}' of the value is not a function", self.describe(atom));
            return Err(self.type_error(&message));
        }
        Ok(Some(method))
    }

    /// ECMA-262's GetIterator for a sync iterator: the iterator `value[Symbol.iterator]()`
    /// gives, and its `next`.
    pub(crate) fn get_iterator(&mut self, value: &Value) -> Result<(Value, Value), Exception> {
        let Some(method) = self.get_method(value, Atom::SYMBOL_ITERATOR)? else {
            let message = format!("{} is not iterable", self.show(value));
            return Err(self.type_error(&message));
        };
        self.iterator_from_method(value, &method)
    }

    /// ECMA-262's GetIteratorFromMethod.
    pub(crate) fn iterator_from_method(
        &mut self,
        value: &Value,
        method: &Value,
    ) -> Result<(Value, Value), Exception> {
        let iterator = self.call(method, value, &[])?;
        if !iterator.is::<JsObject>() {
            return Err(self.type_error("the iterator is not an object"));
        }
        let next = self.word("next");
        let next = self.get_v(&iterator, next.atom())?;
        Ok((iterator, next))
    }

    /// ECMA-262's IteratorNext: the result object `next` gives.
    pub(crate) fn iterator_next(
        &mut self,
        iterator: &Value,
        next: &Value,
        sent: Option<Value>,
    ) -> Result<Value, Exception> {
        let result = match sent {
            Some(sent) => self.call(next, iterator, &[sent])?,
            None => self.call(next, iterator, &[])?,
        };
        if !result.is::<JsObject>() {
            return Err(self.type_error("the iterator's result is not an object"));
        }
        Ok(result)
    }

    /// ECMA-262's IteratorComplete.
    pub(crate) fn iterator_complete(&mut self, result: &Value) -> Result<bool, Exception> {
        let done = self.word("done");
        let done = self.get_v(result, done.atom())?;
        Ok(self.to_boolean(&done))
    }

    /// ECMA-262's IteratorStepValue: the next value, or `None` when the iterator is done.
    /// Each step is a unit of fuel.
    pub(crate) fn iterator_step(
        &mut self,
        iterator: &Value,
        next: &Value,
    ) -> Result<Option<Value>, Exception> {
        self.charge(1)?;
        // `%ArrayIteratorPrototype%.next` of this realm on one of its iterators: the call
        // as it charges and nests, without the result object, which nothing else sees.
        let array_next = self.intrinsic(crate::realm::Intrinsic::ArrayIteratorNext);
        let is_array_iterator = || {
            let object = self.heap.payload::<JsObject>(iterator);
            object.is_some_and(|object| {
                matches!(object.class(), crate::object::Class::ArrayIterator(_))
            })
        };
        if next.bits() == array_next.bits() && is_array_iterator() {
            let nested = self.in_native;
            if nested && self.reentries == crate::limits::MAX_REENTRIES {
                return Err(self.stack_overflow());
            }
            self.charge(1)?;
            self.reentries += u32::from(nested);
            self.in_native = true;
            let step = crate::builtins::iterator::array_iteration_step(self, iterator);
            self.in_native = nested;
            self.reentries -= u32::from(nested);
            return step;
        }
        let result = self.iterator_next(iterator, next, None)?;
        if self.iterator_complete(&result)? {
            return Ok(None);
        }
        self.get_v(&result, Atom::VALUE).map(Some)
    }

    /// ECMA-262's IteratorClose after a normal completion: calls `return` and checks that it
    /// gave an object.
    pub(crate) fn iterator_close(&mut self, iterator: &Value) -> Result<(), Exception> {
        let name = self.word("return");
        let Some(method) = self.get_method(iterator, name.atom())? else {
            return Ok(());
        };
        let result = self.call(&method, iterator, &[])?;
        if !result.is::<JsObject>() {
            return Err(self.type_error("the iterator's return gave no object"));
        }
        Ok(())
    }

    /// ECMA-262's IteratorClose after a throw: calls `return` and ignores what it throws or
    /// gives, so that the exception that ended the loop goes on. Only the end of the call by
    /// a limit is not ignored.
    pub(crate) fn iterator_close_quietly(&mut self, iterator: &Value) -> Result<(), Exception> {
        let name = self.word("return");
        let closed = match self.get_method(iterator, name.atom()) {
            Ok(Some(method)) => self.call(&method, iterator, &[]).map(drop),
            other => other.map(drop),
        };
        match closed {
            Err(exception) if exception.terminated.is_some() => Err(exception),
            _ => Ok(()),
        }
    }

    /// ECMA-262's CreateIteratorResultObject: `{ value, done }`.
    pub(crate) fn iterator_result(&mut self, value: Value, done: bool) -> Value {
        let object = self.new_object();
        let done_name = self.word("done");
        let fields = [
            (Name::fixed(Atom::VALUE), value),
            (done_name, Value::boolean(done)),
        ];
        for (key, value) in fields {
            let defined =
                self.define_own_property(&object, &key, &Descriptor::data(value, Flags::ALL));
            debug_assert!(matches!(defined, Ok(true)), "a new object takes a property");
        }
        object.into()
    }

    /// Every value the iterator still gives, a unit of fuel each.
    pub(crate) fn iterator_to_list(
        &mut self,
        iterator: &Value,
        next: &Value,
    ) -> Result<Vec<Value>, Exception> {
        let mut list = Vec::new();
        // The list is counted against the memory cap while the iterator runs, in steps of
        // 4096 values.
        let mut room: Option<Ref<Room>> = None;
        while let Some(value) = self.iterator_step(iterator, next)? {
            let need = (list.len() as u64 + 1) * Room::VALUE;
            if room.as_ref().is_none_or(|room| room.bytes() < need) {
                drop(room.take());
                room = Some(self.room(need + 4096 * Room::VALUE)?);
            }
            list.push(value);
        }
        Ok(list)
    }

    /// The next value of the iterator record whose three registers start at `record` on the
    /// value stack, or `None` once it is done. A step that throws leaves it done.
    pub(super) fn record_step(&mut self, record: usize) -> Result<Option<Value>, Exception> {
        if self.stack[record + 2].as_boolean() == Some(true) {
            return Ok(None);
        }
        self.stack[record + 2] = Value::boolean(true);
        let (iterator, next) = (self.stack[record].clone(), self.stack[record + 1].clone());
        let value = self.iterator_step(&iterator, &next)?;
        if value.is_some() {
            self.stack[record + 2] = Value::boolean(false);
        }
        Ok(value)
    }
}
