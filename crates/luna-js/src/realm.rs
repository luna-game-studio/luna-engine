//! Realms: each has its own intrinsic objects, which the objects and functions created in
//! it start from.

#![forbid(unsafe_code)]

use crate::atom::{Atom, Name};
use crate::heap::{Accounted, Kind, Ref, References, Trace, Tracer, Value};
use crate::object::{Call, Class, Completion, Descriptor, Flags, Function};
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// The intrinsic objects of a realm, by name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Intrinsic {
    ObjectPrototype,
    FunctionPrototype,
    ArrayPrototype,
    ErrorPrototype,
    EvalErrorPrototype,
    RangeErrorPrototype,
    ReferenceErrorPrototype,
    SyntaxErrorPrototype,
    TypeErrorPrototype,
    UriErrorPrototype,
}

impl Intrinsic {
    /// How many intrinsics a realm's table has room for.
    const COUNT: usize = Intrinsic::UriErrorPrototype as usize + 1;
}

/// The prototypes of `Error` and of the native errors, with their `name`.
const ERRORS: [(Intrinsic, &str); 7] = [
    (Intrinsic::ErrorPrototype, "Error"),
    (Intrinsic::EvalErrorPrototype, "EvalError"),
    (Intrinsic::RangeErrorPrototype, "RangeError"),
    (Intrinsic::ReferenceErrorPrototype, "ReferenceError"),
    (Intrinsic::SyntaxErrorPrototype, "SyntaxError"),
    (Intrinsic::TypeErrorPrototype, "TypeError"),
    (Intrinsic::UriErrorPrototype, "URIError"),
];

/// A realm.
pub struct Realm {
    /// Each intrinsic, or `undefined` until it is created.
    intrinsics: [Value; Intrinsic::COUNT],
}

impl Realm {
    /// The intrinsic `which`, or `undefined` when the realm does not have it yet.
    pub fn intrinsic(&self, which: Intrinsic) -> Value {
        self.intrinsics[which as usize].clone()
    }

    /// Records `value` as the intrinsic `which`.
    pub fn set_intrinsic(&mut self, which: Intrinsic, value: Value) {
        self.intrinsics[which as usize] = value;
    }
}

impl Accounted for Realm {
    const SIZE: u64 = 32 + 8 * Intrinsic::COUNT as u64;
}

impl Trace for Realm {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        self.intrinsics.iter().for_each(|value| tracer.value(value));
    }
}

/// What `%Function.prototype%` does when it is called: nothing.
fn function_prototype(_: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Ok(Value::UNDEFINED)
}

impl Runtime {
    /// A new realm with its intrinsic objects. The first one made is the current realm
    /// until a function of another runs.
    pub fn new_realm(&mut self) -> Ref<Realm> {
        let intrinsics = [const { Value::UNDEFINED }; Intrinsic::COUNT];
        let realm = self.heap.alloc(Realm { intrinsics });
        let outer = self.enter(&realm);

        let object_prototype: Value = self.object_with_proto(&Value::NULL).into();
        self.set_intrinsic(Intrinsic::ObjectPrototype, object_prototype.clone());
        let function = Function::native(realm.clone(), function_prototype);
        let empty = JsString::from_str(&mut self.heap, "");
        let function_prototype = self.function_object(&object_prototype, function, &empty, 0);
        self.set_intrinsic(Intrinsic::FunctionPrototype, function_prototype.into());
        let array_prototype = self.array_with_proto(&object_prototype, Vec::new());
        self.set_intrinsic(Intrinsic::ArrayPrototype, array_prototype.into());

        let hidden = Flags::WRITABLE.with(Flags::CONFIGURABLE);
        let mut error_prototype = object_prototype;
        for (which, name) in ERRORS {
            let prototype = self.object_with_proto(&error_prototype);
            let name = JsString::from_str(&mut self.heap, name);
            let fields = [(Atom::NAME, name), (Atom::MESSAGE, empty.clone())];
            // Only `%Error.prototype%` has a `message`; the others inherit it.
            let own = if which == Intrinsic::ErrorPrototype {
                2
            } else {
                1
            };
            for (key, value) in fields.into_iter().take(own) {
                let field = Descriptor::data(value.into(), hidden);
                self.define_own_property(&prototype, &Name::fixed(key), &field)
                    .expect("an ordinary object defines a property without running code");
            }
            if which == Intrinsic::ErrorPrototype {
                error_prototype = prototype.clone().into();
            }
            self.set_intrinsic(which, prototype.into());
        }

        if outer.is_some() {
            self.leave(outer);
        }
        realm
    }

    /// The current realm: the one of the function that is running, or the first one made.
    pub fn realm(&self) -> Ref<Realm> {
        self.realm.clone().expect("a runtime runs code in a realm")
    }

    /// Makes `realm` the current one and returns the one that was, for [`Runtime::leave`].
    pub fn enter(&mut self, realm: &Ref<Realm>) -> Option<Ref<Realm>> {
        self.realm.replace(realm.clone())
    }

    /// Makes the realm [`Runtime::enter`] returned the current one again.
    pub fn leave(&mut self, outer: Option<Ref<Realm>>) {
        self.realm = outer;
    }

    /// The intrinsic `which` of the current realm.
    pub fn intrinsic(&self, which: Intrinsic) -> Value {
        self.heap.get(&self.realm()).intrinsic(which)
    }

    fn set_intrinsic(&mut self, which: Intrinsic, value: Value) {
        let realm = self.realm();
        self.heap.get_mut(&realm).set_intrinsic(which, value);
    }

    /// A new error object of the current realm whose prototype is the intrinsic `which`.
    pub fn error(&mut self, which: Intrinsic, message: &str) -> Value {
        let proto = self.intrinsic(which);
        let error = self.alloc_object(&proto, Vec::new(), Vec::new(), Class::Error);
        let message = JsString::from_str(&mut self.heap, message);
        let hidden = Flags::WRITABLE.with(Flags::CONFIGURABLE);
        self.add_property(&error, &Name::fixed(Atom::MESSAGE), hidden, message.into());
        error.into()
    }

    /// A `TypeError` to throw.
    pub fn type_error(&mut self, message: &str) -> Exception {
        Exception::new(self.error(Intrinsic::TypeErrorPrototype, message))
    }

    /// A `RangeError` to throw.
    pub fn range_error(&mut self, message: &str) -> Exception {
        Exception::new(self.error(Intrinsic::RangeErrorPrototype, message))
    }
}
