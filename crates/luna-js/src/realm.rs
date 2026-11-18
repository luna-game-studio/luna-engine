//! Realms: each has its own intrinsic objects, which the objects and functions created in
//! it start from.

#![forbid(unsafe_code)]

use crate::atom::{Atom, Name};
use std::collections::HashMap;

use crate::bytecode::{Code, Globals};
use crate::heap::{Accounted, Copier, Kind, Ref, References, Trace, Tracer, Value};
use crate::interp::VarRef;
use crate::object::{
    Call, Class, Completion, Descriptor, Flags, Function, Object, throw_type_error,
};
use crate::runtime::{Exception, Runtime};
use crate::shape::AtomMap;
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
    /// The function that throws a `TypeError` whatever it is called with.
    ThrowTypeError,
    /// `Function.prototype[Symbol.hasInstance]`.
    FunctionHasInstance,
    Object,
    Function,
    Boolean,
    BooleanPrototype,
    Symbol,
    SymbolPrototype,
    Error,
    EvalError,
    RangeError,
    ReferenceError,
    SyntaxError,
    TypeError,
    UriError,
    AggregateError,
    AggregateErrorPrototype,
    Array,
    String,
    StringPrototype,
    Math,
    Number,
    NumberPrototype,
    ParseInt,
    ParseFloat,
    BigInt,
    BigIntPrototype,
    Json,
    Reflect,
    Proxy,
    Date,
    DatePrototype,
    IteratorPrototype,
    ArrayIteratorPrototype,
    StringIteratorPrototype,
    /// `Array.prototype.values`: also an `arguments` object's `[Symbol.iterator]`.
    ArrayPrototypeValues,
    /// `%GeneratorFunction.prototype%`: what a generator function inherits from.
    GeneratorFunctionPrototype,
    /// `%GeneratorPrototype%`: what a generator object inherits from.
    GeneratorPrototype,
    Promise,
    PromisePrototype,
    AsyncFunctionPrototype,
    AsyncGeneratorFunctionPrototype,
    AsyncGeneratorPrototype,
    AsyncIteratorPrototype,
    AsyncFromSyncIteratorPrototype,
    RegExp,
    RegExpPrototype,
    RegExpStringIteratorPrototype,
    Iterator,
    IteratorHelperPrototype,
    WrapForValidIteratorPrototype,
    GeneratorFunction,
    AsyncFunction,
    AsyncGeneratorFunction,
    Map,
    MapPrototype,
    MapIteratorPrototype,
    Set,
    SetPrototype,
    SetIteratorPrototype,
    WeakMap,
    WeakMapPrototype,
    WeakSet,
    WeakSetPrototype,
    WeakRef,
    WeakRefPrototype,
    FinalizationRegistry,
    FinalizationRegistryPrototype,
    ArrayBuffer,
    ArrayBufferPrototype,
    SharedArrayBuffer,
    SharedArrayBufferPrototype,
    DataView,
    DataViewPrototype,
    TypedArray,
    TypedArrayPrototype,
    Int8Array,
    Int8ArrayPrototype,
    Uint8Array,
    Uint8ArrayPrototype,
    Uint8ClampedArray,
    Uint8ClampedArrayPrototype,
    Int16Array,
    Int16ArrayPrototype,
    Uint16Array,
    Uint16ArrayPrototype,
    Int32Array,
    Int32ArrayPrototype,
    Uint32Array,
    Uint32ArrayPrototype,
    Float16Array,
    Float16ArrayPrototype,
    Float32Array,
    Float32ArrayPrototype,
    Float64Array,
    Float64ArrayPrototype,
    BigInt64Array,
    BigInt64ArrayPrototype,
    BigUint64Array,
    BigUint64ArrayPrototype,
    Atomics,
    /// The `Intl` object and its constructors and prototypes, with the feature `intl`.
    Intl,
    IntlLocale,
    IntlLocalePrototype,
    IntlNumberFormat,
    IntlNumberFormatPrototype,
    IntlPluralRulesPrototype,
    IntlCollator,
    IntlCollatorPrototype,
    IntlSegmenterPrototype,
    IntlSegmentsPrototype,
    IntlSegmentIteratorPrototype,
    IntlDateTimeFormat,
    IntlDateTimeFormatPrototype,
    IntlListFormatPrototype,
    IntlDisplayNamesPrototype,
    IntlRelativeTimeFormatPrototype,
    IntlDurationFormatPrototype,
    /// %Intl%.[[FallbackSymbol]], the key a legacy-constructed format sits under.
    IntlFallbackSymbol,
    /// `%ArrayIteratorPrototype%.next`, which an iteration steps without a result object.
    ArrayIteratorNext,
    /// `eval`: a call of it by that name is a direct eval.
    Eval,
}

impl Intrinsic {
    /// How many intrinsics a realm's table has room for.
    const COUNT: usize = Intrinsic::Eval as usize + 1;
}

/// The prototypes of `Error` and of the native errors.
const ERRORS: [Intrinsic; 7] = [
    Intrinsic::ErrorPrototype,
    Intrinsic::EvalErrorPrototype,
    Intrinsic::RangeErrorPrototype,
    Intrinsic::ReferenceErrorPrototype,
    Intrinsic::SyntaxErrorPrototype,
    Intrinsic::TypeErrorPrototype,
    Intrinsic::UriErrorPrototype,
];

/// A `let`, `const` or class binding of the top level of a realm's scripts.
struct Lexical {
    /// Held so that the atom the binding is found by stays its name's.
    _name: Name,
    /// The variable reference the binding lives in.
    cell: Value,
    constant: bool,
}

/// The template objects of one code's tagged templates: each site's constant and object.
type Sites = Vec<(u32, Value)>;

/// The identity the next realm takes: what an inline cache tells realms apart by.
static NEXT_REALM: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_realm() -> u64 {
    NEXT_REALM.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A realm.
pub struct Realm {
    /// Never another realm's.
    id: u64,
    /// Each intrinsic, or `undefined` until it is created.
    intrinsics: [Value; Intrinsic::COUNT],
    /// The global object.
    global: Value,
    /// The global declarative record, in the order of the declarations.
    lexicals: Vec<Lexical>,
    /// Where in `lexicals` each name is.
    lexical_index: AtomMap<u32>,
    /// The template objects of the tagged templates' sites that ran in the realm, by the
    /// code they are in: the code, and each site's constant and object. The code is held so
    /// that its address, which finds it in `template_index`, is not another code's; its
    /// entry goes once nothing else holds it, when none of its sites can run again.
    templates: Vec<(Ref<Code>, Sites)>,
    template_index: HashMap<u64, usize>,
    /// How many sites `templates` has.
    sites: usize,
    /// How many codes `templates` kept when it last let go of those nothing else holds.
    kept: usize,
    /// Whether `eval` and the constructors of functions compile strings in the realm.
    compile_strings: bool,
    /// The modules loaded in the realm, by their names and `type` attributes.
    pub(crate) modules: HashMap<(String, Option<String>), Value>,
    /// The bytes of the names of `modules`.
    pub(crate) module_names: u64,
    /// What the embedder gave the realm for its native functions to read.
    pub(crate) host_data: Option<HostData>,
}

/// What an embedder gives a realm for its native functions: any type of its own.
pub type HostData = std::sync::Arc<dyn std::any::Any + Send + Sync>;

impl Realm {
    /// The intrinsic `which`, or `undefined` when the realm does not have it yet.
    pub fn intrinsic(&self, which: Intrinsic) -> Value {
        self.intrinsics[which as usize].clone()
    }

    /// The global object, as the `this` of sloppy code called without one.
    pub(crate) fn global_this(&self) -> Value {
        self.global.clone()
    }

    /// The realm's identity, never another realm's.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// The global object.
    pub(crate) fn global_value(&self) -> &Value {
        &self.global
    }

    /// How many lexical bindings the global declarative record has.
    pub(crate) fn lexical_count(&self) -> u32 {
        self.lexicals.len() as u32
    }

    /// The variable reference of the lexical binding at `index`.
    pub(crate) fn lexical_at(&self, index: u32) -> Option<&Value> {
        self.lexicals
            .get(index as usize)
            .map(|lexical| &lexical.cell)
    }

    /// Where the lexical binding `atom` is, and whether it is a constant.
    pub(crate) fn lexical_index(&self, atom: crate::atom::Atom) -> Option<(u32, bool)> {
        let index = *self.lexical_index.get(&atom)?;
        Some((index, self.lexicals[index as usize].constant))
    }

    /// The template object of the site `key`: the bits of its code as a value, and its
    /// constant.
    pub(crate) fn template(&self, (code, site): (u64, u32)) -> Option<Value> {
        let index = *self.template_index.get(&code)?;
        let sites = &self.templates[index].1;
        let (_, found) = sites.iter().find(|(index, _)| *index == site)?;
        Some(found.clone())
    }

    pub(crate) fn add_template(&mut self, code: Ref<Code>, index: u32, template: Value) {
        if self.templates.len() >= 2 * self.kept.max(32) {
            self.templates.retain(|(code, _)| code.count() > 1);
            self.sites = self.templates.iter().map(|(_, sites)| sites.len()).sum();
            self.kept = self.templates.len();
            self.template_index.clear();
            for (at, (code, _)) in self.templates.iter().enumerate() {
                let key: Value = code.clone().into();
                self.template_index.insert(key.bits(), at);
            }
        }
        let key: Value = code.clone().into();
        let at = *self.template_index.entry(key.bits()).or_insert_with(|| {
            self.templates.push((code, Vec::new()));
            self.templates.len() - 1
        });
        self.templates[at].1.push((index, template));
        self.sites += 1;
    }

    /// Records `value` as the intrinsic `which`.
    pub fn set_intrinsic(&mut self, which: Intrinsic, value: Value) {
        self.intrinsics[which as usize] = value;
    }
}

impl Accounted for Realm {
    const SIZE: u64 = 272 + 8 * Intrinsic::COUNT as u64;

    fn extra(&self) -> u64 {
        40 * self.lexicals.len() as u64
            + 48 * self.templates.len() as u64
            + 24 * self.sites as u64
            + 64 * self.modules.len() as u64
            + self.module_names
    }
}

impl Trace for Realm {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        self.intrinsics.iter().for_each(|value| tracer.value(value));
        tracer.value(&self.global);
        self.lexicals
            .iter()
            .for_each(|lexical| tracer.value(&lexical.cell));
        self.modules
            .values()
            .for_each(|module| tracer.value(module));
        for (code, sites) in &self.templates {
            tracer.cell(code);
            sites
                .iter()
                .for_each(|(_, template)| tracer.value(template));
        }
    }

    const COPIES: bool = true;

    /// The copy has no host data: its embedder gives it its own.
    fn copy(&self, copier: &mut Copier<'_>) -> Realm {
        let lexicals: Vec<Lexical> = (self.lexicals.iter())
            .map(|lexical| Lexical {
                _name: lexical._name.copy(copier),
                cell: copier.value(&lexical.cell),
                constant: lexical.constant,
            })
            .collect();
        let templates: Vec<(Ref<Code>, Sites)> = (self.templates.iter())
            .map(|(code, sites)| {
                let code = copier.cell(code);
                let sites = sites.iter().map(|(at, object)| (*at, copier.value(object)));
                (code, sites.collect())
            })
            .collect();
        let template_index = (templates.iter().zip(0..))
            .map(|((code, _), at)| (Value::from(code.clone()).bits(), at))
            .collect();
        let modules = (self.modules.iter())
            .map(|(key, module)| (key.clone(), copier.value(module)))
            .collect();
        Realm {
            id: next_realm(),
            intrinsics: std::array::from_fn(|which| copier.value(&self.intrinsics[which])),
            global: copier.value(&self.global),
            lexicals,
            lexical_index: self.lexical_index.clone(),
            templates,
            template_index,
            sites: self.sites,
            kept: self.kept,
            compile_strings: self.compile_strings,
            modules,
            module_names: self.module_names,
            host_data: None,
        }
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
        // Making the intrinsics costs a script no fuel, and cannot fail for want of it.
        self.charging = false;
        let realm = self.heap.alloc(Realm {
            id: next_realm(),
            intrinsics: [const { Value::UNDEFINED }; Intrinsic::COUNT],
            global: Value::UNDEFINED,
            lexicals: Vec::new(),
            lexical_index: AtomMap::default(),
            templates: Vec::new(),
            template_index: HashMap::new(),
            sites: 0,
            kept: 0,
            compile_strings: true,
            modules: HashMap::new(),
            module_names: 0,
            host_data: None,
        });
        let outer = self.enter(&realm);

        let object_prototype: Value = self.object_with_proto(&Value::NULL).into();
        self.set_intrinsic(Intrinsic::ObjectPrototype, object_prototype.clone());
        let function = Function::native(realm.clone(), function_prototype);
        let empty = JsString::from_str(&mut self.heap, "");
        let function_prototype = self.function_object(&object_prototype, function, &empty, 0);
        self.set_intrinsic(Intrinsic::FunctionPrototype, function_prototype.into());
        let array_prototype = self.array_with_proto(&object_prototype, Vec::new());
        self.set_intrinsic(Intrinsic::ArrayPrototype, array_prototype.into());

        // %ThrowTypeError%: its `length` and `name` are fixed, and it takes no property.
        let thrower = self.native_function("", 0, throw_type_error, Value::UNDEFINED);
        for key in [Atom::LENGTH, Atom::NAME] {
            let fixed = Descriptor {
                configurable: Some(false),
                ..Descriptor::default()
            };
            self.ordinary_define_own_property(&thrower, &Name::fixed(key), &fixed);
        }
        self.prevent_extensions(&thrower)
            .expect("an ordinary object stops taking properties");
        self.set_intrinsic(Intrinsic::ThrowTypeError, thrower.into());

        let mut error_prototype = object_prototype;
        for which in ERRORS {
            let prototype = self.object_with_proto(&error_prototype);
            if which == Intrinsic::ErrorPrototype {
                error_prototype = prototype.clone().into();
            }
            self.set_intrinsic(which, prototype.into());
        }

        let global = self.new_object();
        self.heap.get_mut(&realm).global = global.into();
        crate::builtins::install(self);
        self.charging = true;
        self.forgive();

        if outer.is_some() {
            self.leave(outer);
        }
        realm
    }

    /// Lets `eval` and the constructors of functions compile strings in `realm`, or makes
    /// them throw an `EvalError` there instead.
    pub fn set_compile_strings(&mut self, realm: &Ref<Realm>, allowed: bool) {
        self.heap.get_mut(realm).compile_strings = allowed;
    }

    /// An `EvalError` when the current realm compiles no strings.
    pub(crate) fn can_compile_strings(&mut self) -> Result<(), Exception> {
        match self.heap.get(&self.realm()).compile_strings {
            true => Ok(()),
            false => Err(Exception::new(self.error(
                Intrinsic::EvalErrorPrototype,
                "the realm does not compile code from strings",
            ))),
        }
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

    pub(crate) fn set_intrinsic(&mut self, which: Intrinsic, value: Value) {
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
        self.capture_stack(&error);
        error.into()
    }

    /// A `TypeError` to throw.
    pub fn type_error(&mut self, message: &str) -> Exception {
        Exception::new(self.error(Intrinsic::TypeErrorPrototype, message))
    }

    /// A `ReferenceError` to throw.
    pub fn reference_error(&mut self, message: &str) -> Exception {
        Exception::new(self.error(Intrinsic::ReferenceErrorPrototype, message))
    }

    /// A `SyntaxError` to throw.
    pub fn syntax_error(&mut self, message: &str) -> Exception {
        Exception::new(self.error(Intrinsic::SyntaxErrorPrototype, message))
    }

    /// A `RangeError` to throw.
    pub fn range_error(&mut self, message: &str) -> Exception {
        Exception::new(self.error(Intrinsic::RangeErrorPrototype, message))
    }

    /// The `RangeError` of a stack that overflowed, which [`Runtime::is_stack_overflow`]
    /// tells from one a script made.
    pub fn stack_overflow(&mut self) -> Exception {
        let e = self.range_error("Maximum call stack size exceeded");
        self.overflow = Some(e.value.clone());
        e
    }

    /// Whether `value` is the error of the stack's last overflow.
    pub fn is_stack_overflow(&self, value: &Value) -> bool {
        self.overflow
            .as_ref()
            .is_some_and(|o| o.bits() == value.bits())
    }

    /// A `URIError` to throw.
    pub fn uri_error(&mut self, message: &str) -> Exception {
        Exception::new(self.error(Intrinsic::UriErrorPrototype, message))
    }
}

// The global environment: the declarative record of `let`, `const` and class bindings, then
// the global object.
impl Runtime {
    /// The global object of the current realm.
    pub fn global(&self) -> Object {
        let realm = self.realm();
        let global = &self.heap.get(&realm).global;
        global.to_ref().expect("a realm has its global object")
    }

    /// The variable reference of the lexical binding `atom`, and whether it is a constant.
    fn lexical(&self, atom: Atom) -> Option<(Value, bool)> {
        let realm = self.realm();
        let realm = self.heap.get(&realm);
        let lexical = &realm.lexicals[*realm.lexical_index.get(&atom)? as usize];
        Some((lexical.cell.clone(), lexical.constant))
    }

    fn lexical_value(&self, cell: &Value) -> Value {
        self.heap
            .payload::<VarRef>(cell)
            .expect("a variable reference")
            .0
            .clone()
    }

    /// Whether a global binding has the name.
    pub(crate) fn has_global(&mut self, name: &Name) -> Result<bool, Exception> {
        let global = self.global();
        Ok(self.lexical(name.atom()).is_some() || self.has_property(&global, name.atom())?)
    }

    /// The value of the global binding `name`, or `None` when there is none.
    pub(crate) fn get_global(&mut self, name: &Name) -> Result<Option<Value>, Exception> {
        if let Some((cell, _)) = self.lexical(name.atom()) {
            let value = self.lexical_value(&cell);
            if value.is_uninitialized() {
                let message = format!(
                    "cannot access '{}' before initialization",
                    self.describe(name.atom())
                );
                return Err(self.reference_error(&message));
            }
            return Ok(Some(value));
        }
        let global = self.global();
        if !self.has_property(&global, name.atom())? {
            return Ok(None);
        }
        let receiver = global.clone().into();
        self.get(&global, name.atom(), &receiver).map(Some)
    }

    /// Gives a function declared in a block its global twin's value, as sloppy code
    /// assigns it. Where instantiation did not make the twin, a lexical binding has the
    /// name, or the global object neither has the property nor takes one, so the
    /// assignment does nothing either.
    pub(crate) fn set_global_twin(&mut self, name: &Name, value: Value) -> Result<(), Exception> {
        if self.lexical(name.atom()).is_some() {
            return Ok(());
        }
        self.set_global(name, value, false)
    }

    /// Assigns the global binding `name`. Without one, sloppy code makes a property of the
    /// global object and strict code throws.
    pub(crate) fn set_global(
        &mut self,
        name: &Name,
        value: Value,
        strict: bool,
    ) -> Result<(), Exception> {
        let shown = |rt: &Runtime| rt.describe(name.atom());
        if let Some((cell, constant)) = self.lexical(name.atom()) {
            if self.lexical_value(&cell).is_uninitialized() {
                let message = format!("cannot access '{}' before initialization", shown(self));
                return Err(self.reference_error(&message));
            }
            if constant {
                let message = format!("assignment to constant variable '{}'", shown(self));
                return Err(self.type_error(&message));
            }
            self.heap
                .payload_mut::<VarRef>(&cell)
                .expect("a variable reference")
                .0 = value;
            return Ok(());
        }
        let global = self.global();
        if strict && !self.has_property(&global, name.atom())? {
            let message = format!("{} is not defined", shown(self));
            return Err(self.reference_error(&message));
        }
        let receiver = global.clone().into();
        if !self.set(&global, name, value, &receiver)? && strict {
            let message = format!("cannot assign to read-only global '{}'", shown(self));
            return Err(self.type_error(&message));
        }
        Ok(())
    }

    /// Gives the lexical binding `name` its first value.
    pub(crate) fn init_global(&mut self, name: &Name, value: Value) {
        let (cell, _) = self
            .lexical(name.atom())
            .expect("the script declared the binding");
        self.heap
            .payload_mut::<VarRef>(&cell)
            .expect("a variable reference")
            .0 = value;
    }

    /// `delete name` for a global: whether there is no such binding any more.
    pub(crate) fn delete_global(&mut self, name: &Name) -> Result<bool, Exception> {
        if self.lexical(name.atom()).is_some() {
            return Ok(false);
        }
        let global = self.global();
        self.delete(&global, name.atom())
    }

    /// ECMA-262's CreateGlobalFunctionBinding for a script's function declaration.
    /// An eval's declaration makes a binding that `delete` can take away: `deletable`.
    pub(crate) fn define_global_function(
        &mut self,
        name: &Name,
        function: Value,
        deletable: bool,
    ) -> Result<(), Exception> {
        let global = self.global();
        let own = self.get_own_property(&global, name.atom())?;
        let binding = match own {
            Some(own) if own.configurable != Some(true) => Descriptor {
                value: Some(function.clone()),
                ..Descriptor::default()
            },
            _ if deletable => Descriptor::data(function.clone(), Flags::ALL),
            _ => Descriptor::data(function.clone(), Flags::WRITABLE.with(Flags::ENUMERABLE)),
        };
        if !self.define_own_property(&global, name, &binding)? {
            let message = format!("cannot declare the global '{}'", self.describe(name.atom()));
            return Err(self.type_error(&message));
        }
        let receiver = global.clone().into();
        self.set(&global, name, function, &receiver)?;
        Ok(())
    }

    /// ECMA-262's GlobalDeclarationInstantiation, but for the function objects, which the
    /// script's first instructions bind: refuses the declarations that clash with what the
    /// realm has, then makes the `var` properties and the lexical bindings.
    pub(crate) fn declare_globals(&mut self, globals: &Globals) -> Result<(), Exception> {
        let global = self.global();
        let redeclared = |rt: &mut Runtime, name: &Name| {
            let message = format!("'{}' has already been declared", rt.describe(name.atom()));
            rt.syntax_error(&message)
        };
        let cannot = |rt: &mut Runtime, name: &Name| {
            let message = format!("cannot declare the global '{}'", rt.describe(name.atom()));
            rt.type_error(&message)
        };
        for (name, _) in &globals.lexicals {
            let own = self.get_own_property(&global, name.atom())?;
            let restricted = own.is_some_and(|own| own.configurable == Some(false));
            if restricted || self.lexical(name.atom()).is_some() {
                return Err(redeclared(self, name));
            }
        }
        for name in globals.vars.iter().chain(&globals.functions) {
            if self.lexical(name.atom()).is_some() {
                return Err(redeclared(self, name));
            }
        }
        let extensible = self.is_extensible(&global)?;
        for name in &globals.functions {
            let declarable = match self.get_own_property(&global, name.atom())? {
                None => extensible,
                Some(own) => {
                    own.configurable == Some(true)
                        || (own.writable == Some(true) && own.enumerable == Some(true))
                }
            };
            if !declarable {
                return Err(cannot(self, name));
            }
        }
        let flags = match globals.deletable {
            true => Flags::ALL,
            false => Flags::WRITABLE.with(Flags::ENUMERABLE),
        };
        let binding = Descriptor::data(Value::UNDEFINED, flags);
        // A function's property comes before a `var`'s: it is made here, and the script's
        // first instructions give it its function.
        for name in &globals.functions {
            if self.get_own_property(&global, name.atom())?.is_none() {
                self.define_own_property(&global, name, &binding)?;
            }
        }
        for name in &globals.vars {
            let has = self.get_own_property(&global, name.atom())?.is_some();
            if !has && !extensible {
                return Err(cannot(self, name));
            }
            if !has {
                self.define_own_property(&global, name, &binding)?;
            }
        }
        for name in &globals.twins {
            let has = self.get_own_property(&global, name.atom())?.is_some();
            if self.lexical(name.atom()).is_none() && !has && extensible {
                self.define_own_property(&global, name, &binding)?;
            }
        }
        for (name, constant) in &globals.lexicals {
            let cell = self.heap.alloc(VarRef(Value::UNINITIALIZED)).into();
            let realm = self.realm();
            let realm = self.heap.get_mut(&realm);
            realm
                .lexical_index
                .insert(name.atom(), realm.lexicals.len() as u32);
            realm.lexicals.push(Lexical {
                _name: name.clone(),
                cell,
                constant: *constant,
            });
            let realm = self.realm();
            self.heap.reaccount(&realm);
        }
        Ok(())
    }
}
