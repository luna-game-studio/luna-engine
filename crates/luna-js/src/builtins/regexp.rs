//! `RegExp` (ECMA-262 clause 22.2) over the compiled programs of `regexp`: the constructor,
//! `RegExp.escape`, the prototype's `exec`, `test`, `toString`, `compile` (Annex B), the flag
//! getters and the five methods of the well-known symbols, the RegExp String Iterator of
//! `matchAll`, and what `String.prototype`'s methods of regular expressions share with them:
//! IsRegExp, RegExpCreate and GetSubstitution.
//!
//! A loop a script's input decides the length of charges a unit of fuel a round; a list
//! held while a script's code is called back takes a [`Room`] for its values.

use super::{HIDDEN, arg};
use crate::atom::{Atom, Name};
use crate::heap::{Accounted, Kind, Nothing, Ref, Trace, Tracer, Value};
use crate::limits::{BYTES_PER_UNIT, MAX_STRING_LENGTH, Terminated};
use crate::object::{
    Call, Class, Completion, Descriptor, Flags, JsObject, NativeFn, Object, same_value,
};
use crate::realm::Intrinsic;
use crate::regexp::{self, Budget, Input, Match, Program, Stop};
use crate::runtime::{Exception, Room, Runtime};
use crate::shape::Prop;
use crate::string::{CodeUnits, JsString, StringBuilder};

/// A compiled regular expression: its source and its program, which every `RegExp` object
/// made from one literal shares.
pub struct Pattern {
    /// The pattern's text, as `source` escapes it.
    pub(crate) source: JsString,
    pub(crate) program: Program,
}

impl Accounted for Pattern {
    const SIZE: u64 = 144;

    fn extra(&self) -> u64 {
        self.program.accounted_size()
    }
}

impl Trace for Pattern {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}
}

/// Why a pattern and its flags make no regular expression: the error and whether it is in
/// the flags.
pub(crate) struct Invalid {
    pub(crate) error: regexp::Error,
    pub(crate) in_flags: bool,
}

/// The state of a RegExp String Iterator: the regular expression it matches with, the
/// string, and whether it is global, matches code points, and is done.
pub struct RegExpIteration {
    pub(crate) matcher: Value,
    pub(crate) string: Value,
    pub(crate) global: bool,
    pub(crate) unicode: bool,
    pub(crate) done: bool,
}

impl RegExpIteration {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.matcher);
        tracer.value(&self.string);
    }
}

/// The largest integer ToLength gives: 2^53 - 1.
const MAX_LENGTH: f64 = 9_007_199_254_740_991.0;

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::RegExpPrototype, prototype.clone().into());
    let regexp = rt.native_constructor("RegExp", 2, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::RegExp, regexp.clone().into());
    rt.method(&regexp, "escape", 1, escape);
    symbol_getter(
        rt,
        &regexp,
        Atom::SYMBOL_SPECIES,
        "[Symbol.species]",
        this_value,
    );

    rt.getter(&prototype, "flags", flags);
    rt.getter(&prototype, "source", source);
    for (name, get) in [
        ("global", global as NativeFn),
        ("ignoreCase", ignore_case),
        ("multiline", multiline),
        ("dotAll", dot_all),
        ("unicode", unicode),
        ("unicodeSets", unicode_sets),
        ("sticky", sticky),
        ("hasIndices", has_indices),
    ] {
        rt.getter(&prototype, name, get);
    }
    rt.methods(
        &prototype,
        &[
            ("exec", 1, exec),
            ("compile", 2, compile),
            ("test", 1, test),
            ("toString", 0, to_string),
        ],
    );
    for (key, name, length, method) in [
        (
            Atom::SYMBOL_REPLACE,
            "[Symbol.replace]",
            2,
            symbol_replace as NativeFn,
        ),
        (Atom::SYMBOL_MATCH, "[Symbol.match]", 1, symbol_match),
        (
            Atom::SYMBOL_MATCH_ALL,
            "[Symbol.matchAll]",
            1,
            symbol_match_all,
        ),
        (Atom::SYMBOL_SEARCH, "[Symbol.search]", 1, symbol_search),
        (Atom::SYMBOL_SPLIT, "[Symbol.split]", 2, symbol_split),
    ] {
        let function = rt.native_function(name, length, method, Value::UNDEFINED);
        rt.define(&prototype, &Name::fixed(key), function.into(), HIDDEN);
    }
    rt.link(&regexp, &prototype);

    // shortcut: %IteratorPrototype% is made here with only its `[Symbol.iterator]`, until the
    // iteration protocol's own module makes it.
    let iterator = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::IteratorPrototype, iterator.clone().into());
    let function = rt.native_function("[Symbol.iterator]", 0, this_value, Value::UNDEFINED);
    rt.define(
        &iterator,
        &Name::fixed(Atom::SYMBOL_ITERATOR),
        function.into(),
        HIDDEN,
    );
    let strings = rt.object_with_proto(&iterator.into());
    rt.set_intrinsic(
        Intrinsic::RegExpStringIteratorPrototype,
        strings.clone().into(),
    );
    rt.method(&strings, "next", 0, iterator_next);
    let tag = rt.string("RegExp String Iterator").into();
    rt.define(
        &strings,
        &Name::fixed(Atom::SYMBOL_TO_STRING_TAG),
        tag,
        Flags::CONFIGURABLE,
    );
}

/// Gives `object` an accessor whose key is the well-known symbol `key`, with a getter.
fn symbol_getter(rt: &mut Runtime, object: &Object, key: Atom, name: &str, get: NativeFn) {
    let function = rt.native_function(&format!("get {name}"), 0, get, Value::UNDEFINED);
    let accessor = Descriptor::accessor(function.into(), Value::UNDEFINED, Flags::CONFIGURABLE);
    let defined = rt.define_own_property(object, &Name::fixed(key), &accessor);
    assert!(
        matches!(defined, Ok(true)),
        "a built-in object takes its properties"
    );
}

/// `this`, as `get RegExp[Symbol.species]` and `%IteratorPrototype%[Symbol.iterator]` give.
fn this_value(_: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    Ok(this)
}

/// The compiled pattern of a `RegExp` object.
pub(crate) fn pattern_of(rt: &Runtime, value: &Value) -> Option<Ref<Pattern>> {
    match rt.heap.payload::<JsObject>(value).map(JsObject::class) {
        Some(Class::RegExp(pattern)) => Some(pattern.clone()),
        _ => None,
    }
}

/// `this` as an object, as the prototype's generic methods need it.
fn this_object(rt: &mut Runtime, this: &Value, method: &str) -> Result<Object, Exception> {
    match this.to_ref::<JsObject>() {
        Some(object) => Ok(object),
        None => Err(rt.type_error(&format!(
            "RegExp.prototype.{method} needs an object as its this"
        ))),
    }
}

impl Runtime {
    /// Compiles `source` with the flags `flags` spells, charging the work as it goes: the
    /// pattern, or why the two make none.
    pub(crate) fn compile_pattern(
        &mut self,
        source: &JsString,
        flags: &JsString,
    ) -> Result<Result<Ref<Pattern>, Invalid>, Exception> {
        let flags_units: Vec<u16> = flags.units().collect();
        let flags = match regexp::Flags::parse(&flags_units) {
            Ok(flags) => flags,
            Err(error) => {
                let in_flags = true;
                return Ok(Err(Invalid { error, in_flags }));
            }
        };
        let pattern: Vec<u16> = source.units().collect();
        let mut budget = Budget {
            fuel: 0,
            memory: self.heap.room_under_cap(),
        };
        let mut stopped = None;
        let compiled = Program::compile_drawing(&pattern, flags, &mut budget, &mut |wanted| {
            self.draw(wanted).unwrap_or_else(|why| {
                stopped = Some(why);
                0
            })
        });
        self.refund(budget.fuel);
        match compiled {
            Ok(Ok(program)) => Ok(Ok(self.heap.alloc(Pattern {
                source: source.clone(),
                program,
            }))),
            Ok(Err(error)) => {
                let in_flags = false;
                Ok(Err(Invalid { error, in_flags }))
            }
            Err(stop) => Err(stopped.unwrap_or_else(|| stopped_by(stop))),
        }
    }

    /// Matches `pattern` against `input` from `last_index`, charging the work as it goes.
    pub(crate) fn match_pattern(
        &mut self,
        pattern: &Ref<Pattern>,
        input: &JsString,
        last_index: usize,
    ) -> Result<Option<Match>, Exception> {
        let mut budget = Budget {
            fuel: 0,
            memory: self.heap.room_under_cap(),
        };
        let mut stopped = None;
        let found = pattern.program.exec_drawing(
            Input::from(input),
            last_index,
            &mut budget,
            &mut |wanted| {
                self.draw(wanted).unwrap_or_else(|why| {
                    stopped = Some(why);
                    0
                })
            },
        );
        self.refund(budget.fuel);
        found.map_err(|stop| stopped.unwrap_or_else(|| stopped_by(stop)))
    }

    /// A new `RegExp` object of `pattern` whose prototype is `proto`, its `lastIndex` 0.
    fn regexp_object(&mut self, proto: &Value, pattern: Ref<Pattern>) -> Object {
        let key = self.name("lastIndex");
        let props = vec![Prop {
            key,
            flags: Flags::WRITABLE,
        }];
        let class = Class::RegExp(pattern);
        self.alloc_object(proto, props, vec![Value::int32(0)], class)
    }

    /// ECMA-262's RegExpInitialize of `pattern` and `flags`, either `undefined`, which
    /// stands for the empty string: the compiled pattern, or the `SyntaxError` of what
    /// makes none.
    fn initialize(&mut self, pattern: &Value, flags: &Value) -> Result<Ref<Pattern>, Exception> {
        let text = |rt: &mut Runtime, value: &Value| match value.is_undefined() {
            true => Ok(rt.string("")),
            false => rt.to_string(value),
        };
        let source = text(self, pattern)?;
        let flags = text(self, flags)?;
        match self.compile_pattern(&source, &flags)? {
            Ok(pattern) => Ok(pattern),
            Err(Invalid { error, in_flags }) => {
                let what = if in_flags { "flags" } else { "pattern" };
                let message = format!("invalid regular expression {what}: {}", error.message);
                Err(self.syntax_error(&message))
            }
        }
    }

    /// ECMA-262's RegExpCreate: a `RegExp` of the current realm.
    pub(crate) fn regexp_create(&mut self, pattern: &Value, flags: &Value) -> Completion {
        let proto = self.intrinsic(Intrinsic::RegExpPrototype);
        let pattern = self.initialize(pattern, flags)?;
        Ok(self.regexp_object(&proto, pattern).into())
    }

    /// The `RegExp` object a regular-expression literal evaluates to: a new one each time,
    /// over the program its compile made.
    pub(crate) fn regexp_literal(&mut self, pattern: &Value) -> Value {
        let pattern = pattern.to_ref::<Pattern>().expect("a literal's pattern");
        let proto = self.intrinsic(Intrinsic::RegExpPrototype);
        self.regexp_object(&proto, pattern).into()
    }

    /// ECMA-262's IsRegExp.
    pub(crate) fn is_regexp(&mut self, value: &Value) -> Result<bool, Exception> {
        let Some(object) = value.to_ref::<JsObject>() else {
            return Ok(false);
        };
        let matcher = self.get(&object, Atom::SYMBOL_MATCH, value)?;
        if !matcher.is_undefined() {
            return Ok(self.to_boolean(&matcher));
        }
        Ok(pattern_of(self, value).is_some())
    }

    /// ECMA-262's SpeciesConstructor.
    pub(crate) fn species_constructor(
        &mut self,
        object: &Object,
        default: Intrinsic,
    ) -> Result<Value, Exception> {
        let constructor = self.get(object, Atom::CONSTRUCTOR, &object.clone().into())?;
        if constructor.is_undefined() {
            return Ok(self.intrinsic(default));
        }
        let Some(constructor) = constructor.to_ref::<JsObject>() else {
            return Err(self.type_error("the constructor is not an object"));
        };
        let species = self.get(
            &constructor,
            Atom::SYMBOL_SPECIES,
            &constructor.clone().into(),
        )?;
        if species.is_undefined() || species.is_null() {
            return Ok(self.intrinsic(default));
        }
        match self.is_constructor(&species) {
            true => Ok(species),
            false => {
                Err(self.type_error("the constructor's [Symbol.species] is not a constructor"))
            }
        }
    }

    /// ECMA-262's GetMethod: the function `value` has at `key`, or nothing.
    pub(crate) fn get_method(
        &mut self,
        value: &Value,
        key: Atom,
    ) -> Result<Option<Value>, Exception> {
        let method = self.get_v(value, key)?;
        if method.is_undefined() || method.is_null() {
            return Ok(None);
        }
        match self.is_callable(&method) {
            true => Ok(Some(method)),
            false => {
                let message = format!("'{}' is not a function", self.describe(key));
                Err(self.type_error(&message))
            }
        }
    }

    /// ECMA-262's ToLength.
    pub(crate) fn to_length(&mut self, value: &Value) -> Result<u64, Exception> {
        let integer = self.to_integer_or_infinity(value)?;
        Ok(integer.clamp(0.0, MAX_LENGTH) as u64)
    }
}

/// The end a stop of the matcher gives the call.
fn stopped_by(stop: Stop) -> Exception {
    Exception::terminated(match stop {
        Stop::Fuel => Terminated::Fuel,
        Stop::Memory => Terminated::Memory,
    })
}

/// `RegExp(pattern, flags)` called: a pattern that is a regular expression whose
/// `constructor` is `RegExp` is given back when no flags are given.
fn call(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let new_target = rt.heap.get(&call.realm).intrinsic(Intrinsic::RegExp);
    let (pattern, flags) = (arg(args, 0), arg(args, 1));
    let is_regexp = rt.is_regexp(&pattern)?;
    if is_regexp && flags.is_undefined() {
        let constructor = rt.get_v(&pattern, Atom::CONSTRUCTOR)?;
        if rt.strictly_equal(&constructor, &new_target) {
            return Ok(pattern);
        }
    }
    regexp_from(rt, &pattern, &flags, is_regexp, &new_target)
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let new_target = call.new_target.clone();
    let pattern = arg(args, 0);
    let is_regexp = call.rt.is_regexp(&pattern)?;
    regexp_from(call.rt, &pattern, &arg(args, 1), is_regexp, &new_target)
}

/// The `RegExp` constructor's steps after its check of a call: the source and flags of a
/// regular expression given as the pattern, else the pattern and flags as they are.
fn regexp_from(
    rt: &mut Runtime,
    pattern: &Value,
    flags: &Value,
    is_regexp: bool,
    new_target: &Value,
) -> Completion {
    let (source, flags) = match pattern_of(rt, pattern) {
        Some(compiled) => {
            let flags = match flags.is_undefined() {
                true => rt.string(&compiled.program.flags().to_string()).into(),
                false => flags.clone(),
            };
            (compiled.source.clone().into(), flags)
        }
        None if is_regexp => {
            let key = rt.name("source");
            let source = rt.get_v(pattern, key.atom())?;
            let flags = match flags.is_undefined() {
                true => {
                    let key = rt.name("flags");
                    rt.get_v(pattern, key.atom())?
                }
                false => flags.clone(),
            };
            (source, flags)
        }
        None => (pattern.clone(), flags.clone()),
    };
    // RegExpAlloc reads the prototype before RegExpInitialize converts the two.
    let proto = rt.prototype_from_constructor(new_target, Intrinsic::RegExpPrototype)?;
    let compiled = rt.initialize(&source, &flags)?;
    Ok(rt.regexp_object(&proto, compiled).into())
}

/// `RegExp.escape(string)`.
fn escape(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let Some(text) = JsString::from_value(&arg(args, 0)) else {
        return Err(rt.type_error("RegExp.escape needs a string"));
    };
    rt.charge(text.len() as u64 / BYTES_PER_UNIT)?;
    let mut out = StringBuilder::new();
    let hex = |out: &mut StringBuilder, prefix: &str, value: u32, digits: usize| {
        out.push_str(&format!("{prefix}{value:0digits$x}"));
    };
    let mut index = 0;
    while index < text.len() {
        let (code, count) = super::string::code_point(&text, index);
        let ascii = char::from_u32(code).filter(char::is_ascii);
        match ascii {
            Some(c) if index == 0 && c.is_ascii_alphanumeric() => hex(&mut out, "\\x", code, 2),
            Some(c) if "^$\\.*+?()[]{}|/".contains(c) => {
                out.push(u16::from(b'\\'));
                out.push(code as u16);
            }
            Some('\t') => out.push_str("\\t"),
            Some('\n') => out.push_str("\\n"),
            Some('\u{B}') => out.push_str("\\v"),
            Some('\u{C}') => out.push_str("\\f"),
            Some('\r') => out.push_str("\\r"),
            _ if is_escaped_by_code(code) => match code {
                0..=0xFF => hex(&mut out, "\\x", code, 2),
                0x10000.. => {
                    let mut units = [0; 2];
                    let pair = char::from_u32(code)
                        .expect("a code point")
                        .encode_utf16(&mut units);
                    pair.iter()
                        .for_each(|unit| hex(&mut out, "\\u", u32::from(*unit), 4));
                }
                _ => hex(&mut out, "\\u", code, 4),
            },
            _ => (index..index + count).for_each(|at| out.push(text.unit(at).expect("inside"))),
        }
        index += count;
        // Checked as the string grows, so that a long text ends once it is too long.
        if index % 4096 < count {
            rt.string_room(out.len(), out.is_latin1())?;
        }
    }
    super::string::room(rt, out.len(), out.is_latin1())?;
    Ok(out.finish(&mut rt.heap).into())
}

/// Whether `RegExp.escape` writes `code` as a hexadecimal escape: the punctuators that are
/// not syntax characters, white space, line terminators and lone surrogates.
fn is_escaped_by_code(code: u32) -> bool {
    matches!(char::from_u32(code), Some(c) if ",-=<>#&!%:;@~'`\"".contains(c))
        || crate::unicode::is_white_space(code)
        || (0xD800..=0xDFFF).contains(&code)
}

/// RegExpHasFlag: whether `this` has `flag`, `undefined` for `RegExp.prototype` itself.
fn has_flag(call: &mut Call<'_>, this: &Value, flag: regexp::Flags, name: &str) -> Completion {
    let rt = &mut *call.rt;
    if !this.is::<JsObject>() {
        return Err(rt.type_error(&format!(
            "RegExp.prototype.{name} needs an object as its this"
        )));
    }
    if let Some(pattern) = pattern_of(rt, this) {
        return Ok(Value::boolean(pattern.program.flags().contains(flag)));
    }
    let prototype = rt
        .heap
        .get(&call.realm)
        .intrinsic(Intrinsic::RegExpPrototype);
    if rt.strictly_equal(this, &prototype) {
        return Ok(Value::UNDEFINED);
    }
    Err(rt.type_error(&format!(
        "RegExp.prototype.{name} needs a regular expression as its this"
    )))
}

macro_rules! flag_getters {
    ($($name:ident, $flag:ident, $text:literal;)*) => {
        $(
            fn $name(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
                has_flag(call, &this, regexp::Flags::$flag, $text)
            }
        )*
    };
}

flag_getters! {
    global, GLOBAL, "global";
    ignore_case, IGNORE_CASE, "ignoreCase";
    multiline, MULTILINE, "multiline";
    dot_all, DOT_ALL, "dotAll";
    unicode, UNICODE, "unicode";
    unicode_sets, UNICODE_SETS, "unicodeSets";
    sticky, STICKY, "sticky";
    has_indices, HAS_INDICES, "hasIndices";
}

/// `get RegExp.prototype.flags`: a letter for each flag property that is true, in the order
/// `dgimsuvy`.
fn flags(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = this_object(rt, &this, "flags")?;
    let mut letters = String::new();
    for (name, letter) in [
        ("hasIndices", 'd'),
        ("global", 'g'),
        ("ignoreCase", 'i'),
        ("multiline", 'm'),
        ("dotAll", 's'),
        ("unicode", 'u'),
        ("unicodeSets", 'v'),
        ("sticky", 'y'),
    ] {
        let key = rt.name(name);
        let value = rt.get(&object, key.atom(), &this)?;
        if rt.to_boolean(&value) {
            letters.push(letter);
        }
    }
    Ok(rt.string(&letters).into())
}

/// `get RegExp.prototype.source`: the pattern written so that a literal of it reads back
/// as the same pattern, `(?:)` for none.
fn source(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if !this.is::<JsObject>() {
        return Err(rt.type_error("RegExp.prototype.source needs an object as its this"));
    }
    let Some(pattern) = pattern_of(rt, &this) else {
        let prototype = rt
            .heap
            .get(&call.realm)
            .intrinsic(Intrinsic::RegExpPrototype);
        if rt.strictly_equal(&this, &prototype) {
            return Ok(rt.string("(?:)").into());
        }
        return Err(rt.type_error("RegExp.prototype.source needs a regular expression as its this"));
    };
    let text = &pattern.source;
    if text.is_empty() {
        return Ok(rt.string("(?:)").into());
    }
    rt.charge(text.len() as u64 / BYTES_PER_UNIT)?;
    // EscapeRegExpPattern: a slash outside a class, and the line terminators, escaped or
    // not, as the escapes that match them. The room is checked as the text grows, each
    // character written as up to six.
    let unit_at = |at: usize| text.unit(at).expect("inside the source");
    let (mut out, mut at, mut in_class) = (StringBuilder::new(), 0, false);
    while at < text.len() {
        let escaped = unit_at(at) == 0x5C && at + 1 < text.len();
        let unit = unit_at(at + usize::from(escaped));
        match unit {
            0x0A => out.push_str("\\n"),
            0x0D => out.push_str("\\r"),
            0x2028 => out.push_str("\\u2028"),
            0x2029 => out.push_str("\\u2029"),
            0x2F if !escaped && !in_class => out.push_str("\\/"),
            _ if escaped => {
                out.push(0x5C);
                out.push(unit);
            }
            0x5B => {
                in_class = true;
                out.push(unit);
            }
            0x5D => {
                in_class = false;
                out.push(unit);
            }
            _ => out.push(unit),
        }
        at += 1 + usize::from(escaped);
        rt.string_room(out.len(), out.is_latin1())?;
    }
    super::string::room(rt, out.len(), out.is_latin1())?;
    Ok(out.finish(&mut rt.heap).into())
}

/// `RegExp.prototype.toString`.
fn to_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = this_object(rt, &this, "toString")?;
    let key = rt.name("source");
    let source = rt.get(&object, key.atom(), &this)?;
    let source = rt.to_string(&source)?;
    let key = rt.name("flags");
    let flags = rt.get(&object, key.atom(), &this)?;
    let flags = rt.to_string(&flags)?;
    let slash = rt.string("/");
    let text = rt.concat(&slash, &source)?;
    let text = rt.concat(&text, &slash)?;
    Ok(rt.concat(&text, &flags)?.into())
}

/// `RegExp.prototype.compile(pattern, flags)` (Annex B): compiles `this` again in place,
/// from a pattern and flags or from another regular expression, with `lastIndex` 0.
fn compile(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if pattern_of(rt, &this).is_none() {
        return Err(
            rt.type_error("RegExp.prototype.compile needs a regular expression as its this")
        );
    }
    let (pattern, flags) = (arg(args, 0), arg(args, 1));
    let compiled = match pattern_of(rt, &pattern) {
        Some(compiled) if flags.is_undefined() => compiled,
        Some(_) => {
            return Err(rt.type_error("a regular expression is compiled again without new flags"));
        }
        None => rt.initialize(&pattern, &flags)?,
    };
    let object = this.to_ref::<JsObject>().expect("a regular expression");
    *rt.heap.get_mut(&object).class_mut() = Class::RegExp(compiled);
    rt.heap.reaccount(&object);
    set_last_index(rt, &object, Value::int32(0))?;
    Ok(this)
}

/// Set(object, "lastIndex", value, true).
fn set_last_index(rt: &mut Runtime, object: &Object, value: Value) -> Result<(), Exception> {
    let key = rt.name("lastIndex");
    if rt.set(object, &key, value, &object.clone().into())? {
        return Ok(());
    }
    Err(rt.type_error("cannot set lastIndex of the regular expression"))
}

/// ToLength(Get(object, "lastIndex")).
fn last_index(rt: &mut Runtime, object: &Object) -> Result<u64, Exception> {
    let key = rt.name("lastIndex");
    let value = rt.get(object, key.atom(), &object.clone().into())?;
    rt.to_length(&value)
}

/// The index of a number as a value: an int32 when it is one.
fn index_value(index: u64) -> Value {
    super::number(index as f64)
}

/// ECMA-262's AdvanceStringIndex.
fn advance(text: &JsString, index: u64, unicode: bool) -> u64 {
    if !unicode || index + 1 >= text.len() as u64 {
        return index + 1;
    }
    index + super::string::code_point(text, index as usize).1 as u64
}

/// ECMA-262's RegExpBuiltinExec.
fn builtin_exec(rt: &mut Runtime, object: &Object, text: &JsString) -> Completion {
    let mut index = last_index(rt, object)?;
    // Read after `lastIndex`, whose conversion may compile the object again.
    let pattern = pattern_of(rt, &object.clone().into()).expect("a regular expression");
    let flags = pattern.program.flags();
    let (global, sticky) = (
        flags.contains(regexp::Flags::GLOBAL),
        flags.contains(regexp::Flags::STICKY),
    );
    if !global && !sticky {
        index = 0;
    }
    let found = match index > text.len() as u64 {
        true => None,
        false => rt.match_pattern(&pattern, text, index as usize)?,
    };
    let Some(found) = found else {
        if global || sticky {
            set_last_index(rt, object, Value::int32(0))?;
        }
        return Ok(Value::NULL);
    };
    let whole = found.captures[0].clone().expect("the whole match");
    if global || sticky {
        set_last_index(rt, object, index_value(whole.end as u64))?;
    }
    match_result(rt, &pattern, text, &found)
}

/// The array `exec` gives for a match: the captures, `index`, `input`, `groups`, and with
/// the flag `d` the `indices`.
fn match_result(
    rt: &mut Runtime,
    pattern: &Ref<Pattern>,
    text: &JsString,
    found: &Match,
) -> Completion {
    let program = &pattern.program;
    let names = program.group_names();
    rt.charge(names.len() as u64)?;
    let mut captures = Vec::with_capacity(found.captures.len());
    for capture in &found.captures {
        captures.push(match capture {
            Some(range) => super::string::part(rt, text, range.start, range.end)?,
            None => Value::UNDEFINED,
        });
    }
    let array = rt.new_array(captures.clone());
    let start = found.captures[0].as_ref().expect("the whole match").start;
    let key = rt.name("index");
    rt.create_data_property(&array, &key, index_value(start as u64))?;
    let key = rt.name("input");
    rt.create_data_property(&array, &key, text.clone().into())?;
    let has_groups = names.iter().any(Option::is_some);
    let groups = |rt: &mut Runtime, values: &[Value]| -> Result<Value, Exception> {
        if !has_groups {
            return Ok(Value::UNDEFINED);
        }
        let groups = rt.object_with_proto(&Value::NULL);
        for (group, name) in names.iter().enumerate() {
            let Some(name) = name else { continue };
            let key = rt.name(name);
            // Of the groups of one name, the one that took part, else the first.
            if values[group].is_undefined() && rt.has_property(&groups, key.atom())? {
                continue;
            }
            rt.create_data_property(&groups, &key, values[group].clone())?;
        }
        Ok(groups.into())
    };
    let value = groups(rt, &captures)?;
    let key = rt.name("groups");
    rt.create_data_property(&array, &key, value)?;
    if program.flags().contains(regexp::Flags::HAS_INDICES) {
        let mut pairs = Vec::with_capacity(found.captures.len());
        for capture in &found.captures {
            pairs.push(match capture {
                Some(range) => {
                    let pair = vec![
                        index_value(range.start as u64),
                        index_value(range.end as u64),
                    ];
                    rt.new_array(pair).into()
                }
                None => Value::UNDEFINED,
            });
        }
        let indices = rt.new_array(pairs.clone());
        let value = groups(rt, &pairs)?;
        let key = rt.name("groups");
        rt.create_data_property(&indices, &key, value)?;
        let key = rt.name("indices");
        rt.create_data_property(&array, &key, indices.into())?;
    }
    Ok(array.into())
}

/// ECMA-262's RegExpExec: the object's own `exec` when it has one, else the built-in's.
fn regexp_exec(rt: &mut Runtime, object: &Object, text: &JsString) -> Completion {
    let key = rt.name("exec");
    let exec = rt.get(object, key.atom(), &object.clone().into())?;
    if rt.is_callable(&exec) {
        let result = rt.call(&exec, &object.clone().into(), &[text.clone().into()])?;
        if !result.is::<JsObject>() && !result.is_null() {
            return Err(rt.type_error("exec gave neither an object nor null"));
        }
        return Ok(result);
    }
    if pattern_of(rt, &object.clone().into()).is_none() {
        return Err(rt.type_error("exec needs a regular expression"));
    }
    builtin_exec(rt, object, text)
}

/// `RegExp.prototype.exec(string)`.
fn exec(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if pattern_of(rt, &this).is_none() {
        return Err(rt.type_error("RegExp.prototype.exec needs a regular expression as its this"));
    }
    let text = rt.to_string(&arg(args, 0))?;
    let object = this.to_ref::<JsObject>().expect("a regular expression");
    builtin_exec(rt, &object, &text)
}

/// `RegExp.prototype.test(string)`.
fn test(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = this_object(rt, &this, "test")?;
    let text = rt.to_string(&arg(args, 0))?;
    Ok(Value::boolean(!regexp_exec(rt, &object, &text)?.is_null()))
}

/// The flags a regular expression's `flags` property spells, as a string.
fn flags_text(rt: &mut Runtime, object: &Object) -> Result<JsString, Exception> {
    let key = rt.name("flags");
    let flags = rt.get(object, key.atom(), &object.clone().into())?;
    rt.to_string(&flags)
}

fn has_unit(text: &JsString, letter: u8) -> bool {
    text.units().any(|unit| unit == u16::from(letter))
}

/// ToString(Get(result, "0")).
fn matched_text(rt: &mut Runtime, result: &Value) -> Result<JsString, Exception> {
    let first = rt.get_v(result, Name::index(0).expect("an index").atom())?;
    rt.to_string(&first)
}

/// `RegExp.prototype[Symbol.match](string)`.
fn symbol_match(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = this_object(rt, &this, "[Symbol.match]")?;
    let text = rt.to_string(&arg(args, 0))?;
    let flags = flags_text(rt, &object)?;
    if !has_unit(&flags, b'g') {
        return regexp_exec(rt, &object, &text);
    }
    let unicode = has_unit(&flags, b'u') || has_unit(&flags, b'v');
    set_last_index(rt, &object, Value::int32(0))?;
    let array = rt.new_array(Vec::new());
    let mut count = 0;
    loop {
        rt.charge(1)?;
        let result = regexp_exec(rt, &object, &text)?;
        if result.is_null() {
            return Ok(if count == 0 {
                Value::NULL
            } else {
                array.into()
            });
        }
        let matched = matched_text(rt, &result)?;
        let key = rt.index_key(count);
        rt.create_data_property(&array, &key, matched.clone().into())?;
        if matched.is_empty() {
            let index = last_index(rt, &object)?;
            set_last_index(rt, &object, index_value(advance(&text, index, unicode)))?;
        }
        count += 1;
    }
}

/// `RegExp.prototype[Symbol.matchAll](string)`: a RegExp String Iterator over a copy of
/// the regular expression, made by its species constructor.
fn symbol_match_all(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = this_object(rt, &this, "[Symbol.matchAll]")?;
    let text = rt.to_string(&arg(args, 0))?;
    let constructor = rt.species_constructor(&object, Intrinsic::RegExp)?;
    let flags = flags_text(rt, &object)?;
    let matcher = rt.construct(
        &constructor,
        &[this.clone(), flags.clone().into()],
        &constructor,
    )?;
    let index = last_index(rt, &object)?;
    let matcher_object = rt.to_object(&matcher)?;
    set_last_index(rt, &matcher_object, index_value(index))?;
    let proto = rt.intrinsic(Intrinsic::RegExpStringIteratorPrototype);
    let iteration = RegExpIteration {
        matcher,
        string: text.into(),
        global: has_unit(&flags, b'g'),
        unicode: has_unit(&flags, b'u') || has_unit(&flags, b'v'),
        done: false,
    };
    let class = Class::RegExpStringIterator(Box::new(iteration));
    Ok(rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

/// An iterator result object: `{ value, done }`.
fn iterator_result(rt: &mut Runtime, value: Value, done: bool) -> Completion {
    let object = rt.new_object();
    let key = rt.name("value");
    rt.create_data_property(&object, &key, value)?;
    let key = rt.name("done");
    rt.create_data_property(&object, &key, Value::boolean(done))?;
    Ok(object.into())
}

/// `%RegExpStringIteratorPrototype%.next()`.
fn iterator_next(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let state = match rt.heap.payload::<JsObject>(&this).map(JsObject::class) {
        Some(Class::RegExpStringIterator(state)) => (
            state.matcher.clone(),
            state.string.clone(),
            state.global,
            state.unicode,
            state.done,
        ),
        _ => return Err(rt.type_error("next needs a RegExp String Iterator as its this")),
    };
    let (matcher, string, global, unicode, done) = state;
    if done {
        return iterator_result(rt, Value::UNDEFINED, true);
    }
    let finish = |rt: &mut Runtime| {
        let object = this.to_ref::<JsObject>().expect("an iterator");
        if let Class::RegExpStringIterator(state) = rt.heap.get_mut(&object).class_mut() {
            state.done = true;
        }
    };
    let object = rt.to_object(&matcher)?;
    let text = JsString::from_value(&string).expect("the iterated string");
    let result = regexp_exec(rt, &object, &text)?;
    if result.is_null() {
        finish(rt);
        return iterator_result(rt, Value::UNDEFINED, true);
    }
    if !global {
        finish(rt);
        return iterator_result(rt, result, false);
    }
    if matched_text(rt, &result)?.is_empty() {
        let index = last_index(rt, &object)?;
        set_last_index(rt, &object, index_value(advance(&text, index, unicode)))?;
    }
    iterator_result(rt, result, false)
}

/// `RegExp.prototype[Symbol.search](string)`.
fn symbol_search(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = this_object(rt, &this, "[Symbol.search]")?;
    let text = rt.to_string(&arg(args, 0))?;
    let key = rt.name("lastIndex");
    let previous = rt.get(&object, key.atom(), &this)?;
    let zero = Value::int32(0);
    if !same_value(&previous, &zero) {
        set_last_index(rt, &object, zero)?;
    }
    let result = regexp_exec(rt, &object, &text)?;
    let current = rt.get(&object, key.atom(), &this)?;
    if !same_value(&current, &previous) {
        set_last_index(rt, &object, previous)?;
    }
    if result.is_null() {
        return Ok(Value::int32(-1));
    }
    let key = rt.name("index");
    rt.get_v(&result, key.atom())
}

/// `RegExp.prototype[Symbol.split](string, limit)`: matches a sticky copy of the regular
/// expression, made by its species constructor, at each position in turn.
fn symbol_split(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = this_object(rt, &this, "[Symbol.split]")?;
    let text = rt.to_string(&arg(args, 0))?;
    let constructor = rt.species_constructor(&object, Intrinsic::RegExp)?;
    let flags = flags_text(rt, &object)?;
    let unicode = has_unit(&flags, b'u') || has_unit(&flags, b'v');
    let new_flags = match has_unit(&flags, b'y') {
        true => flags,
        false => {
            let y = rt.string("y");
            rt.concat(&flags, &y)?
        }
    };
    let splitter = rt.construct(
        &constructor,
        &[this.clone(), new_flags.into()],
        &constructor,
    )?;
    let splitter = rt.to_object(&splitter)?;
    let array = rt.new_array(Vec::new());
    let limit = match arg(args, 1) {
        limit if limit.is_undefined() => u32::MAX,
        limit => luna_js_num::to_uint32(rt.to_number(&limit)?),
    };
    if limit == 0 {
        return Ok(array.into());
    }
    let size = text.len() as u64;
    if size == 0 {
        if regexp_exec(rt, &splitter, &text)?.is_null() {
            rt.create_data_property(&array, &Name::index(0).expect("an index"), text.into())?;
        }
        return Ok(array.into());
    }
    let mut count: u64 = 0;
    let mut push = |rt: &mut Runtime, value: Value| -> Result<bool, Exception> {
        let key = rt.index_key(count);
        rt.create_data_property(&array, &key, value)?;
        count += 1;
        Ok(count == u64::from(limit))
    };
    let (mut p, mut q) = (0u64, 0u64);
    while q < size {
        rt.charge(1)?;
        set_last_index(rt, &splitter, index_value(q))?;
        let found = regexp_exec(rt, &splitter, &text)?;
        if found.is_null() {
            q = advance(&text, q, unicode);
            continue;
        }
        let end = last_index(rt, &splitter)?.min(size);
        if end == p {
            q = advance(&text, q, unicode);
            continue;
        }
        let part = super::string::part(rt, &text, p as usize, q as usize)?;
        if push(rt, part)? {
            return Ok(array.into());
        }
        p = end;
        let found_object = rt.to_object(&found)?;
        let captures = rt.length_of(&found_object)?.saturating_sub(1);
        for index in 1..=captures {
            rt.charge(1)?;
            let key = rt.index_key(index);
            let capture = rt.get_v(&found, key.atom())?;
            if push(rt, capture)? {
                return Ok(array.into());
            }
        }
        q = p;
    }
    let part = super::string::part(rt, &text, p as usize, size as usize)?;
    push(rt, part)?;
    Ok(array.into())
}

/// The code units of `text` from `start` to `end`, appended.
pub(super) fn push_part(out: &mut StringBuilder, text: &JsString, start: usize, end: usize) {
    match text.code_units() {
        CodeUnits::Latin1(units) => units[start..end]
            .iter()
            .for_each(|unit| out.push(u16::from(*unit))),
        CodeUnits::Utf16(units) => units[start..end].iter().for_each(|unit| out.push(*unit)),
    }
}

/// A string built while scripts may run, as `replace` builds its result: each piece is
/// charged a unit per 64 bytes and checked against the cap and the longest string before it
/// is appended, and what is built stays counted against the cap, in steps of 64 KiB, until
/// the string is made.
pub(super) struct Growing {
    out: StringBuilder,
    room: Option<Ref<Room>>,
    /// The bytes charged for so far.
    charged: u64,
}

impl Growing {
    /// How much more than it holds the room is taken for at a time.
    const STEP: u64 = 64 << 10;

    pub(super) fn new() -> Growing {
        Growing {
            out: StringBuilder::new(),
            room: None,
            charged: 0,
        }
    }

    /// Charges and makes room for `more` code units, of one byte each when `latin1`.
    fn reserve(&mut self, rt: &mut Runtime, more: usize, latin1: bool) -> Result<(), Exception> {
        let length = self.out.len().saturating_add(more);
        let latin1 = latin1 && self.out.is_latin1();
        let bytes = length as u64 * if latin1 { 1 } else { 2 };
        let units = bytes.saturating_sub(self.charged) / BYTES_PER_UNIT;
        if units > 0 {
            rt.charge(units)?;
            self.charged += units * BYTES_PER_UNIT;
        }
        if length > MAX_STRING_LENGTH || self.room.as_ref().is_none_or(|room| room.bytes() < bytes)
        {
            drop(self.room.take());
            rt.string_room(length, latin1)?;
            let room = match rt.room(bytes + Self::STEP) {
                Ok(room) => room,
                Err(_) => rt.room(bytes)?,
            };
            self.room = Some(room);
        }
        Ok(())
    }

    pub(super) fn push_string(
        &mut self,
        rt: &mut Runtime,
        string: &JsString,
    ) -> Result<(), Exception> {
        self.reserve(rt, string.len(), string.is_latin1())?;
        self.out.push_string(string);
        Ok(())
    }

    /// Appends the code units of `text` from `start` to `end`.
    pub(super) fn push_part(
        &mut self,
        rt: &mut Runtime,
        text: &JsString,
        start: usize,
        end: usize,
    ) -> Result<(), Exception> {
        self.reserve(rt, end.saturating_sub(start), text.is_latin1())?;
        push_part(&mut self.out, text, start, end);
        Ok(())
    }

    fn push_units(&mut self, rt: &mut Runtime, units: &[u16]) -> Result<(), Exception> {
        self.reserve(rt, units.len(), units.iter().all(|unit| *unit < 0x100))?;
        units.iter().for_each(|unit| self.out.push(*unit));
        Ok(())
    }

    /// The string built, made once the room held for it is given back.
    pub(super) fn finish(mut self, rt: &mut Runtime) -> Result<JsString, Exception> {
        drop(self.room.take());
        rt.string_room(self.out.len(), self.out.is_latin1())?;
        Ok(self.out.finish(&mut rt.heap))
    }
}

/// ECMA-262's GetSubstitution: `template` with its `$` forms replaced, appended to `out`.
/// It reads the named captures through `groups` when there are any.
#[allow(clippy::too_many_arguments)]
pub(super) fn substitute(
    rt: &mut Runtime,
    out: &mut Growing,
    matched: &JsString,
    text: &JsString,
    position: usize,
    captures: &[Value],
    groups: Option<&Object>,
    template: &JsString,
) -> Result<(), Exception> {
    rt.charge(template.len() as u64 / BYTES_PER_UNIT)?;
    let units: Vec<u16> = template.units().collect();
    let digit = |at: usize| {
        units
            .get(at)
            .filter(|unit| (0x30..=0x39).contains(*unit))
            .map(|unit| usize::from(*unit - 0x30))
    };
    let mut at = 0;
    while at < units.len() {
        let dollar = units[at..]
            .iter()
            .position(|unit| *unit == u16::from(b'$'))
            .map_or(units.len(), |found| at + found);
        if dollar > at || dollar + 1 == units.len() {
            let end = dollar.max(at + 1);
            out.push_units(rt, &units[at..end])?;
            at = end;
            continue;
        }
        match units[at + 1] {
            0x24 => {
                out.push_units(rt, &units[at..at + 1])?;
                at += 2;
            }
            0x60 => {
                out.push_part(rt, text, 0, position)?;
                at += 2;
            }
            0x26 => {
                out.push_string(rt, matched)?;
                at += 2;
            }
            0x27 => {
                let tail = (position + matched.len()).min(text.len());
                out.push_part(rt, text, tail, text.len())?;
                at += 2;
            }
            0x30..=0x39 => {
                let first = digit(at + 1).expect("a digit");
                let (index, length) = match digit(at + 2) {
                    Some(second)
                        if first * 10 + second <= captures.len() && first * 10 + second > 0 =>
                    {
                        (first * 10 + second, 3)
                    }
                    _ => (first, 2),
                };
                match (1..=captures.len()).contains(&index) {
                    true => {
                        if let Some(capture) = JsString::from_value(&captures[index - 1]) {
                            out.push_string(rt, &capture)?;
                        }
                    }
                    false => out.push_units(rt, &units[at..at + length])?,
                }
                at += length;
            }
            0x3C => {
                let close = units[at + 2..]
                    .iter()
                    .position(|unit| *unit == u16::from(b'>'));
                match (close, groups) {
                    (Some(close), Some(groups)) => {
                        let name =
                            JsString::from_utf16(&mut rt.heap, &units[at + 2..at + 2 + close]);
                        let key = rt.intern(&name);
                        let capture = rt.get(groups, key.atom(), &groups.clone().into())?;
                        if !capture.is_undefined() {
                            let capture = rt.to_string(&capture)?;
                            out.push_string(rt, &capture)?;
                        }
                        at += close + 3;
                    }
                    _ => {
                        out.push_units(rt, &units[at..at + 2])?;
                        at += 2;
                    }
                }
            }
            _ => {
                out.push_units(rt, &units[at..at + 1])?;
                at += 1;
            }
        }
    }
    Ok(())
}

/// `RegExp.prototype[Symbol.replace](string, replaceValue)`.
fn symbol_replace(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = this_object(rt, &this, "[Symbol.replace]")?;
    let text = rt.to_string(&arg(args, 0))?;
    let replacer = arg(args, 1);
    let functional = rt.is_callable(&replacer);
    let template = match functional {
        true => None,
        false => Some(rt.to_string(&replacer)?),
    };
    let flags = flags_text(rt, &object)?;
    let global = has_unit(&flags, b'g');
    let unicode = has_unit(&flags, b'u') || has_unit(&flags, b'v');
    if global {
        set_last_index(rt, &object, Value::int32(0))?;
    }
    // The results are held while the script's `exec` and replacer run.
    let mut results = Vec::new();
    let mut _room = rt.room(0)?;
    loop {
        rt.charge(1)?;
        let result = regexp_exec(rt, &object, &text)?;
        if result.is_null() {
            break;
        }
        results.push(result.clone());
        if results.len().is_power_of_two() {
            _room = rt.room(results.len() as u64 * 2 * Room::VALUE)?;
        }
        if !global {
            break;
        }
        if matched_text(rt, &result)?.is_empty() {
            let index = last_index(rt, &object)?;
            set_last_index(rt, &object, index_value(advance(&text, index, unicode)))?;
        }
    }
    // The result is counted against the cap while the replacer runs.
    let mut out = Growing::new();
    let mut next_position = 0;
    for result in &results {
        rt.charge(1)?;
        let result_object = rt.to_object(result)?;
        let count = rt.length_of(&result_object)?.saturating_sub(1);
        let matched = matched_text(rt, result)?;
        let key = rt.name("index");
        let position = rt.get_v(result, key.atom())?;
        let position = rt
            .to_integer_or_infinity(&position)?
            .clamp(0.0, text.len() as f64) as usize;
        let _captures_room = rt.room(count.saturating_mul(Room::VALUE))?;
        let mut captures = Vec::new();
        for index in 1..=count {
            rt.charge(1)?;
            let key = rt.index_key(index);
            let capture = rt.get_v(result, key.atom())?;
            captures.push(match capture.is_undefined() {
                true => capture,
                false => rt.to_string(&capture)?.into(),
            });
        }
        let key = rt.name("groups");
        let groups = rt.get_v(result, key.atom())?;
        // A replacement before the end of the last one is made and left out.
        let kept = position >= next_position;
        match &template {
            None => {
                let mut arguments = vec![matched.clone().into()];
                arguments.extend(captures);
                arguments.push(index_value(position as u64));
                arguments.push(text.clone().into());
                if !groups.is_undefined() {
                    arguments.push(groups);
                }
                let value = rt.call(&replacer, &Value::UNDEFINED, &arguments)?;
                let replacement = rt.to_string(&value)?;
                if kept {
                    out.push_part(rt, &text, next_position, position)?;
                    out.push_string(rt, &replacement)?;
                }
            }
            Some(template) => {
                let groups = match groups.is_undefined() {
                    true => None,
                    false => Some(rt.to_object(&groups)?),
                };
                let mut left_out = Growing::new();
                let into = match kept {
                    true => {
                        out.push_part(rt, &text, next_position, position)?;
                        &mut out
                    }
                    false => &mut left_out,
                };
                substitute(
                    rt,
                    into,
                    &matched,
                    &text,
                    position,
                    &captures,
                    groups.as_ref(),
                    template,
                )?;
            }
        }
        if kept {
            next_position = position + matched.len();
        }
    }
    if next_position < text.len() {
        out.push_part(rt, &text, next_position, text.len())?;
    }
    Ok(out.finish(rt)?.into())
}
