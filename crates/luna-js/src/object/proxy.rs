//! Proxies (ECMA-262 10.5): exotic objects whose thirteen internal methods call their
//! handler's traps and check ECMA-262's invariants against the target. A proxy whose target
//! is callable is callable, and constructible when the target is. Revoking a proxy clears
//! its target and handler, after which every internal method throws.
//!
//! Each internal method of a proxy is a re-entry: a chain of proxies, with traps or without,
//! is bounded by the re-entries the stack allows, not by the Rust stack.

use std::collections::HashSet;

use super::{Class, Descriptor, JsObject, Keys, Object, same_value};
use crate::atom::{Atom, Name};
use crate::heap::{Tracer, Value};
use crate::limits::MAX_REENTRIES;
use crate::object::Completion;
use crate::runtime::{Exception, Runtime};

/// A proxy's target and handler, both `null` once it is revoked; and whether it is callable
/// and constructible, which its target decided when it was made.
pub struct Proxy {
    pub(crate) target: Value,
    pub(crate) handler: Value,
    pub(crate) callable: bool,
    pub(crate) constructor: bool,
}

impl Proxy {
    /// Its copy for the heap `copier` copies into.
    pub(super) fn copy(&self, copier: &mut crate::heap::Copier<'_>) -> Proxy {
        Proxy {
            target: copier.value(&self.target),
            handler: copier.value(&self.handler),
            callable: self.callable,
            constructor: self.constructor,
        }
    }

    pub(super) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.target);
        tracer.value(&self.handler);
    }
}

impl Runtime {
    /// The proxy `value` is, when it is one.
    pub(crate) fn proxy<'a>(&'a self, value: &'a Value) -> Option<&'a Proxy> {
        match &self.heap.payload::<JsObject>(value)?.class {
            Class::Proxy(proxy) => Some(proxy),
            _ => None,
        }
    }

    /// Whether `object` is a proxy.
    pub(crate) fn is_proxy(&self, object: &Object) -> bool {
        matches!(self.heap.get(object).class, Class::Proxy(_))
    }

    /// ECMA-262's ProxyCreate.
    pub(crate) fn proxy_create(
        &mut self,
        target: &Value,
        handler: &Value,
    ) -> Result<Object, Exception> {
        if !target.is::<JsObject>() || !handler.is::<JsObject>() {
            return Err(self.type_error("a proxy's target and handler are objects"));
        }
        let proxy = Proxy {
            target: target.clone(),
            handler: handler.clone(),
            callable: self.is_callable(target),
            constructor: self.is_constructor(target),
        };
        let class = Class::Proxy(Box::new(proxy));
        Ok(self.alloc_object(&Value::NULL, Vec::new(), Vec::new(), class))
    }

    /// Revokes the proxy `object`.
    pub(crate) fn proxy_revoke(&mut self, object: &Value) {
        if let Some(JsObject {
            class: Class::Proxy(proxy),
            ..
        }) = self.heap.payload_mut::<JsObject>(object)
        {
            proxy.target = Value::NULL;
            proxy.handler = Value::NULL;
        }
    }

    /// The target and handler of the proxy `object`, or a `TypeError` once it is revoked.
    pub(crate) fn proxy_parts(&mut self, object: &Value) -> Result<(Object, Value), Exception> {
        let proxy = self.proxy(object).expect("a proxy");
        let (target, handler) = (proxy.target.clone(), proxy.handler.clone());
        match target.to_ref::<JsObject>() {
            Some(target) => Ok((target, handler)),
            None => Err(self.type_error("the proxy is revoked")),
        }
    }

    /// Runs one internal method of a proxy as a re-entry.
    fn reentered<T>(
        &mut self,
        method: impl FnOnce(&mut Runtime) -> Result<T, Exception>,
    ) -> Result<T, Exception> {
        if self.reentries >= MAX_REENTRIES {
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        self.reentries += 1;
        let result = method(self);
        self.reentries -= 1;
        result
    }

    /// The target, the handler and its trap `name` of the proxy `object`: `None` for the
    /// trap when the handler has none.
    fn trap(
        &mut self,
        object: &Object,
        name: &'static str,
    ) -> Result<(Object, Value, Option<Value>), Exception> {
        let (target, handler) = self.proxy_parts(&object.clone().into())?;
        let key = self.word(name);
        let trap = self.get_method(&handler, key.atom())?;
        Ok((target, handler, trap))
    }

    /// Calls a trap: a call, charged as one.
    fn call_trap(&mut self, trap: &Value, handler: &Value, args: &[Value]) -> Completion {
        self.call(trap, handler, args)
    }

    /// A trap's result as a boolean.
    fn trap_says(
        &mut self,
        trap: &Value,
        handler: &Value,
        args: &[Value],
    ) -> Result<bool, Exception> {
        let result = self.call_trap(trap, handler, args)?;
        Ok(self.to_boolean(&result))
    }

    /// The key as the value a trap is given.
    fn key_argument(&mut self, atom: Atom) -> Value {
        let name = self.atoms.name(atom);
        self.property_key_value(&name)
    }

    pub(super) fn proxy_get_prototype_of(&mut self, object: &Object) -> Completion {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "getPrototypeOf")?;
            let Some(trap) = trap else {
                return rt.get_prototype_of(&target);
            };
            let proto = rt.call_trap(&trap, &handler, &[target.clone().into()])?;
            if !proto.is::<JsObject>() && !proto.is_null() {
                return Err(rt.type_error("getPrototypeOf's trap gave neither an object nor null"));
            }
            if rt.is_extensible(&target)? {
                return Ok(proto);
            }
            let target_proto = rt.get_prototype_of(&target)?;
            if !same_value(&proto, &target_proto) {
                return Err(
                    rt.type_error("getPrototypeOf's trap disagrees with a non-extensible target")
                );
            }
            Ok(proto)
        })
    }

    pub(super) fn proxy_set_prototype_of(
        &mut self,
        object: &Object,
        proto: &Value,
    ) -> Result<bool, Exception> {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "setPrototypeOf")?;
            let Some(trap) = trap else {
                return rt.set_prototype_of(&target, proto);
            };
            if !rt.trap_says(&trap, &handler, &[target.clone().into(), proto.clone()])? {
                return Ok(false);
            }
            if rt.is_extensible(&target)? {
                return Ok(true);
            }
            let target_proto = rt.get_prototype_of(&target)?;
            if !same_value(proto, &target_proto) {
                return Err(
                    rt.type_error("setPrototypeOf's trap succeeded for a non-extensible target")
                );
            }
            Ok(true)
        })
    }

    pub(super) fn proxy_is_extensible(&mut self, object: &Object) -> Result<bool, Exception> {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "isExtensible")?;
            let Some(trap) = trap else {
                return rt.is_extensible(&target);
            };
            let result = rt.trap_says(&trap, &handler, &[target.clone().into()])?;
            if result != rt.is_extensible(&target)? {
                return Err(rt.type_error("isExtensible's trap disagrees with the target"));
            }
            Ok(result)
        })
    }

    pub(super) fn proxy_prevent_extensions(&mut self, object: &Object) -> Result<bool, Exception> {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "preventExtensions")?;
            let Some(trap) = trap else {
                return rt.prevent_extensions(&target);
            };
            let result = rt.trap_says(&trap, &handler, &[target.clone().into()])?;
            if result && rt.is_extensible(&target)? {
                return Err(
                    rt.type_error("preventExtensions' trap succeeded for an extensible target")
                );
            }
            Ok(result)
        })
    }

    pub(super) fn proxy_get_own_property(
        &mut self,
        object: &Object,
        atom: Atom,
    ) -> Result<Option<Descriptor>, Exception> {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "getOwnPropertyDescriptor")?;
            let Some(trap) = trap else {
                return rt.get_own_property(&target, atom);
            };
            let key = rt.key_argument(atom);
            let result = rt.call_trap(&trap, &handler, &[target.clone().into(), key])?;
            if !result.is::<JsObject>() && !result.is_undefined() {
                return Err(rt.type_error("getOwnPropertyDescriptor's trap gave neither an object nor undefined"));
            }
            let target_desc = rt.get_own_property(&target, atom)?;
            if result.is_undefined() {
                let Some(target_desc) = target_desc else {
                    return Ok(None);
                };
                if target_desc.configurable == Some(false) {
                    return Err(rt.type_error("getOwnPropertyDescriptor's trap hid a non-configurable property"));
                }
                if !rt.is_extensible(&target)? {
                    return Err(rt.type_error("getOwnPropertyDescriptor's trap hid a property of a non-extensible target"));
                }
                return Ok(None);
            }
            let extensible = rt.is_extensible(&target)?;
            let mut desc = rt.to_property_descriptor(&result)?;
            complete(&mut desc);
            if !compatible(extensible, &desc, target_desc.as_ref()) {
                return Err(rt.type_error("getOwnPropertyDescriptor's trap gave a descriptor the target cannot have"));
            }
            if desc.configurable == Some(false) {
                match &target_desc {
                    None => return Err(rt.type_error("getOwnPropertyDescriptor's trap reported a missing property non-configurable")),
                    Some(current) if current.configurable == Some(true) => {
                        return Err(rt.type_error("getOwnPropertyDescriptor's trap reported a configurable property non-configurable"));
                    }
                    Some(current) if desc.writable == Some(false) && current.writable == Some(true) => {
                        return Err(rt.type_error("getOwnPropertyDescriptor's trap reported a writable property read-only"));
                    }
                    _ => {}
                }
            }
            Ok(Some(desc))
        })
    }

    pub(super) fn proxy_define_own_property(
        &mut self,
        object: &Object,
        key: &Name,
        desc: &Descriptor,
    ) -> Result<bool, Exception> {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "defineProperty")?;
            let Some(trap) = trap else {
                return rt.define_own_property(&target, key, desc);
            };
            let descriptor = rt.from_property_descriptor(desc);
            let key_value = rt.property_key_value(key);
            let args = [target.clone().into(), key_value, descriptor];
            if !rt.trap_says(&trap, &handler, &args)? {
                return Ok(false);
            }
            let target_desc = rt.get_own_property(&target, key.atom())?;
            let extensible = rt.is_extensible(&target)?;
            let config_false = desc.configurable == Some(false);
            match target_desc {
                None if !extensible => Err(rt.type_error("defineProperty's trap added a property to a non-extensible target")),
                None if config_false => Err(rt.type_error("defineProperty's trap defined a missing property non-configurable")),
                None => Ok(true),
                Some(current) => {
                    if !compatible(extensible, desc, Some(&current)) {
                        return Err(rt.type_error("defineProperty's trap accepted a descriptor the target cannot take"));
                    }
                    if config_false && current.configurable == Some(true) {
                        return Err(rt.type_error("defineProperty's trap made a configurable property non-configurable"));
                    }
                    let read_only = current.is_data() && current.configurable == Some(false) && current.writable == Some(true);
                    if read_only && desc.writable == Some(false) {
                        return Err(rt.type_error("defineProperty's trap made a writable non-configurable property read-only"));
                    }
                    Ok(true)
                }
            }
        })
    }

    pub(super) fn proxy_has_property(
        &mut self,
        object: &Object,
        atom: Atom,
    ) -> Result<bool, Exception> {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "has")?;
            let Some(trap) = trap else {
                return rt.has_property(&target, atom);
            };
            let key = rt.key_argument(atom);
            let result = rt.trap_says(&trap, &handler, &[target.clone().into(), key])?;
            if !result && let Some(current) = rt.get_own_property(&target, atom)? {
                if current.configurable == Some(false) {
                    return Err(rt.type_error("has' trap hid a non-configurable property"));
                }
                if !rt.is_extensible(&target)? {
                    return Err(
                        rt.type_error("has' trap hid a property of a non-extensible target")
                    );
                }
            }
            Ok(result)
        })
    }

    pub(super) fn proxy_get(
        &mut self,
        object: &Object,
        atom: Atom,
        receiver: &Value,
    ) -> Completion {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "get")?;
            let Some(trap) = trap else {
                return rt.get(&target, atom, receiver);
            };
            let key = rt.key_argument(atom);
            let result = rt.call_trap(
                &trap,
                &handler,
                &[target.clone().into(), key, receiver.clone()],
            )?;
            if let Some(current) = rt.get_own_property(&target, atom)?
                && current.configurable == Some(false)
            {
                let value_differs = current.is_data()
                    && current.writable == Some(false)
                    && !same_value(&result, current.value.as_ref().unwrap_or(&Value::UNDEFINED));
                let getter_missing = current.is_accessor()
                    && current.get.as_ref().is_none_or(Value::is_undefined)
                    && !result.is_undefined();
                if value_differs || getter_missing {
                    return Err(
                        rt.type_error("get's trap disagrees with a non-configurable property")
                    );
                }
            }
            Ok(result)
        })
    }

    pub(super) fn proxy_set(
        &mut self,
        object: &Object,
        key: &Name,
        value: Value,
        receiver: &Value,
    ) -> Result<bool, Exception> {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "set")?;
            let Some(trap) = trap else {
                return rt.set(&target, key, value, receiver);
            };
            let key_value = rt.property_key_value(key);
            let args = [
                target.clone().into(),
                key_value,
                value.clone(),
                receiver.clone(),
            ];
            if !rt.trap_says(&trap, &handler, &args)? {
                return Ok(false);
            }
            if let Some(current) = rt.get_own_property(&target, key.atom())?
                && current.configurable == Some(false)
            {
                let value_differs = current.is_data()
                    && current.writable == Some(false)
                    && !same_value(&value, current.value.as_ref().unwrap_or(&Value::UNDEFINED));
                let setter_missing =
                    current.is_accessor() && current.set.as_ref().is_none_or(Value::is_undefined);
                if value_differs || setter_missing {
                    return Err(rt.type_error(
                        "set's trap succeeded for a non-configurable property that cannot change",
                    ));
                }
            }
            Ok(true)
        })
    }

    pub(super) fn proxy_delete(&mut self, object: &Object, atom: Atom) -> Result<bool, Exception> {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "deleteProperty")?;
            let Some(trap) = trap else {
                return rt.delete(&target, atom);
            };
            let key = rt.key_argument(atom);
            if !rt.trap_says(&trap, &handler, &[target.clone().into(), key])? {
                return Ok(false);
            }
            let Some(current) = rt.get_own_property(&target, atom)? else {
                return Ok(true);
            };
            if current.configurable == Some(false) {
                return Err(
                    rt.type_error("deleteProperty's trap deleted a non-configurable property")
                );
            }
            if !rt.is_extensible(&target)? {
                return Err(rt.type_error(
                    "deleteProperty's trap deleted a property of a non-extensible target",
                ));
            }
            Ok(true)
        })
    }

    pub(super) fn proxy_own_property_keys(&mut self, object: &Object) -> Result<Keys, Exception> {
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(object, "ownKeys")?;
            let Some(trap) = trap else {
                return rt.own_property_keys(&target);
            };
            let result = rt.call_trap(&trap, &handler, &[target.clone().into()])?;
            let Some(array) = result.to_ref::<JsObject>() else {
                return Err(rt.type_error("ownKeys' trap gave no object"));
            };
            let length = rt.length_of(&array)?;
            // The keys and the set of them grow with what the trap gave, not its `length`:
            // four values' room a key.
            let mut growing = None;
            let mut keys = Vec::new();
            let mut seen = HashSet::new();
            for index in 0..length {
                rt.charge(1)?;
                rt.room_for(&mut growing, 4 * (keys.len() as u64 + 1))?;
                let element = rt.element(&array, index)?;
                let is_key = crate::string::JsString::from_value(&element).is_some()
                    || crate::atom::Symbol::from_value(&element).is_some();
                if !is_key {
                    return Err(rt.type_error(
                        "ownKeys' trap gave a key that is neither a string nor a symbol",
                    ));
                }
                let key = rt.to_property_key(&element)?;
                if !seen.insert(key.atom()) {
                    return Err(rt.type_error("ownKeys' trap gave a key twice"));
                }
                keys.push(key);
            }
            let room = match growing {
                Some(room) => room,
                None => rt.room(0)?,
            };
            let extensible = rt.is_extensible(&target)?;
            let target_keys = rt.own_property_keys(&target)?;
            let (mut configurable, mut fixed) = (Vec::new(), Vec::new());
            for key in target_keys {
                rt.charge(1)?;
                match rt.get_own_property(&target, key.atom())? {
                    Some(desc) if desc.configurable == Some(false) => fixed.push(key.atom()),
                    _ => configurable.push(key.atom()),
                }
            }
            if extensible && fixed.is_empty() {
                return Ok(Keys {
                    list: keys,
                    _room: room,
                });
            }
            let mut unchecked = seen;
            for atom in fixed {
                rt.charge(1)?;
                if !unchecked.remove(&atom) {
                    return Err(rt.type_error("ownKeys' trap left out a non-configurable key"));
                }
            }
            if extensible {
                return Ok(Keys {
                    list: keys,
                    _room: room,
                });
            }
            for atom in configurable {
                rt.charge(1)?;
                if !unchecked.remove(&atom) {
                    return Err(
                        rt.type_error("ownKeys' trap left out a key of a non-extensible target")
                    );
                }
            }
            if !unchecked.is_empty() {
                return Err(
                    rt.type_error("ownKeys' trap gave a key a non-extensible target does not have")
                );
            }
            Ok(Keys {
                list: keys,
                _room: room,
            })
        })
    }

    /// The proxy's `[[Call]]`.
    pub(crate) fn proxy_call(&mut self, proxy: &Value, this: &Value, args: &[Value]) -> Completion {
        let object = proxy.to_ref::<JsObject>().expect("a proxy is an object");
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(&object, "apply")?;
            let Some(trap) = trap else {
                return rt.call(&target.into(), this, args);
            };
            rt.charge(args.len() as u64)?;
            let array = rt.new_array(args.to_vec());
            rt.call_trap(
                &trap,
                &handler,
                &[target.into(), this.clone(), array.into()],
            )
        })
    }

    /// The proxy's `[[Construct]]`.
    pub(crate) fn proxy_construct(
        &mut self,
        proxy: &Value,
        args: &[Value],
        new_target: &Value,
    ) -> Completion {
        let object = proxy.to_ref::<JsObject>().expect("a proxy is an object");
        self.reentered(|rt| {
            let (target, handler, trap) = rt.trap(&object, "construct")?;
            let Some(trap) = trap else {
                return rt.construct(&target.into(), args, new_target);
            };
            rt.charge(args.len() as u64)?;
            let array = rt.new_array(args.to_vec());
            let made = rt.call_trap(
                &trap,
                &handler,
                &[target.into(), array.into(), new_target.clone()],
            )?;
            match made.is::<JsObject>() {
                true => Ok(made),
                false => Err(rt.type_error("construct's trap gave no object")),
            }
        })
    }
}

/// ECMA-262's CompletePropertyDescriptor.
fn complete(desc: &mut Descriptor) {
    if desc.is_accessor() {
        desc.get.get_or_insert(Value::UNDEFINED);
        desc.set.get_or_insert(Value::UNDEFINED);
    } else {
        desc.value.get_or_insert(Value::UNDEFINED);
        desc.writable.get_or_insert(false);
    }
    desc.enumerable.get_or_insert(false);
    desc.configurable.get_or_insert(false);
}

/// ECMA-262's IsCompatiblePropertyDescriptor: whether an object, extensible or not, whose
/// property is `current` (or none) could take `desc` for it.
fn compatible(extensible: bool, desc: &Descriptor, current: Option<&Descriptor>) -> bool {
    let Some(current) = current else {
        return extensible;
    };
    if current.configurable == Some(true) {
        return true;
    }
    if desc.configurable == Some(true) {
        return false;
    }
    if desc.enumerable.is_some() && desc.enumerable != current.enumerable {
        return false;
    }
    let generic = !desc.is_accessor() && !desc.is_data();
    if !generic && desc.is_accessor() != current.is_accessor() {
        return false;
    }
    let changes = |field: &Option<Value>, now: &Option<Value>| {
        field
            .as_ref()
            .is_some_and(|new| !same_value(new, now.as_ref().unwrap_or(&Value::UNDEFINED)))
    };
    if current.is_accessor() {
        return !changes(&desc.get, &current.get) && !changes(&desc.set, &current.set);
    }
    if current.writable == Some(false) {
        return desc.writable != Some(true) && !changes(&desc.value, &current.value);
    }
    true
}
