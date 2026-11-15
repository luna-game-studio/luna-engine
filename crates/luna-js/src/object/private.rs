//! A class's private elements: fields, methods and accessors stored on an object under a
//! private name, a symbol no list of the object's own keys has. They are found on the object
//! itself, never on its prototypes, and are added also to an object that is not extensible.

use super::{Accessor, Flags, JsObject, Object, Own};
use crate::atom::{Name, Symbol};
use crate::heap::Value;
use crate::object::Completion;
use crate::runtime::{Exception, Runtime};

/// What a private method is added as.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrivateKind {
    Method,
    Getter,
    Setter,
}

impl Runtime {
    /// The private name `name` holds, and the object `value` is; a `TypeError` naming what
    /// was `doing` when `value` is not an object.
    fn private_target(
        &mut self,
        value: &Value,
        name: &Value,
        doing: &str,
    ) -> Result<(Object, Name), Exception> {
        let name = Symbol::from_value(name).expect("a private name").name();
        match value.to_ref::<JsObject>() {
            Some(object) => Ok((object, name)),
            None => {
                let message = format!(
                    "cannot {doing} the private member {} of {}",
                    self.describe_private(&name),
                    self.show(value)
                );
                Err(self.type_error(&message))
            }
        }
    }

    /// `#name`, as an error reads it.
    fn describe_private(&self, name: &Name) -> String {
        let symbol = name.symbol().expect("a private name is a symbol");
        let text = symbol.description().map(crate::testing::text);
        text.unwrap_or_default()
    }

    fn no_private(&mut self, name: &Name, doing: &str) -> Exception {
        let message = format!(
            "cannot {doing} the private member {}: the object does not have it",
            self.describe_private(name)
        );
        self.type_error(&message)
    }

    /// `object.#name`: ECMA-262's PrivateGet.
    pub(crate) fn private_get(&mut self, object: &Value, name: &Value) -> Completion {
        let (target, name) = self.private_target(object, name, "read")?;
        match self.own(&target, name.atom()) {
            Some(Own::Slot(slot, flags)) if flags.has(Flags::ACCESSOR) => {
                let (get, _) = self.accessor(&target, slot);
                if get.is_undefined() {
                    let message = format!(
                        "the private accessor {} has no getter",
                        self.describe_private(&name)
                    );
                    return Err(self.type_error(&message));
                }
                self.call(&get, object, &[])
            }
            Some(Own::Slot(slot, flags)) => Ok(self.data(&target, slot, flags)),
            _ => Err(self.no_private(&name, "read")),
        }
    }

    /// `object.#name = value`: ECMA-262's PrivateSet.
    pub(crate) fn private_set(
        &mut self,
        object: &Value,
        name: &Value,
        value: Value,
    ) -> Result<(), Exception> {
        let (target, name) = self.private_target(object, name, "write")?;
        match self.own(&target, name.atom()) {
            Some(Own::Slot(slot, flags)) if flags.has(Flags::ACCESSOR) => {
                let (_, set) = self.accessor(&target, slot);
                if set.is_undefined() {
                    let message = format!(
                        "the private accessor {} has no setter",
                        self.describe_private(&name)
                    );
                    return Err(self.type_error(&message));
                }
                self.call(&set, object, &[value])?;
                Ok(())
            }
            Some(Own::Slot(slot, flags)) if flags.has(Flags::WRITABLE) => {
                self.set_data(&target, slot, flags, value);
                Ok(())
            }
            Some(Own::Slot(..)) => {
                let message = format!(
                    "the private method {} may not be assigned",
                    self.describe_private(&name)
                );
                Err(self.type_error(&message))
            }
            _ => Err(self.no_private(&name, "write")),
        }
    }

    /// `#name in object`.
    pub(crate) fn private_has(&mut self, object: &Value, name: &Value) -> Result<bool, Exception> {
        if !object.is::<JsObject>() {
            let message = format!(
                "the right-hand side of 'in' is not an object: {}",
                self.show(object)
            );
            return Err(self.type_error(&message));
        }
        let (target, name) = self.private_target(object, name, "test")?;
        Ok(self.own(&target, name.atom()).is_some())
    }

    /// ECMA-262's PrivateFieldAdd: a `TypeError` when the object has the field already.
    pub(crate) fn private_add(
        &mut self,
        object: &Value,
        name: &Value,
        value: Value,
    ) -> Result<(), Exception> {
        let (target, name) = self.private_target(object, name, "add")?;
        if self.own(&target, name.atom()).is_some() {
            let message = format!(
                "the object already has the private member {}",
                self.describe_private(&name)
            );
            return Err(self.type_error(&message));
        }
        self.add_property(&target, &name, Flags::WRITABLE, value);
        Ok(())
    }

    /// ECMA-262's PrivateMethodOrAccessorAdd: a method is read-only; a getter and a setter
    /// of one name are one accessor.
    pub(crate) fn private_add_method(
        &mut self,
        object: &Value,
        name: &Value,
        function: Value,
        kind: PrivateKind,
    ) -> Result<(), Exception> {
        let (target, name) = self.private_target(object, name, "add")?;
        let existing = self.own(&target, name.atom());
        if let (PrivateKind::Setter, Some(Own::Slot(slot, flags))) = (kind, existing)
            && flags.has(Flags::ACCESSOR)
            && self.accessor(&target, slot).1.is_undefined()
        {
            // The getter of the same name was added just before.
            let get = self.accessor(&target, slot).0;
            let cell = self.heap.alloc(Accessor { get, set: function });
            self.set_slot(&target, slot, cell.into());
            return Ok(());
        }
        if existing.is_some() {
            let message = format!(
                "the object already has the private member {}",
                self.describe_private(&name)
            );
            return Err(self.type_error(&message));
        }
        let (flags, slot) = match kind {
            PrivateKind::Method => (Flags::NONE, function),
            PrivateKind::Getter => {
                let accessor = Accessor {
                    get: function,
                    set: Value::UNDEFINED,
                };
                (Flags::ACCESSOR, self.heap.alloc(accessor).into())
            }
            PrivateKind::Setter => {
                let accessor = Accessor {
                    get: Value::UNDEFINED,
                    set: function,
                };
                (Flags::ACCESSOR, self.heap.alloc(accessor).into())
            }
        };
        self.add_property(&target, &name, flags, slot);
        Ok(())
    }
}
