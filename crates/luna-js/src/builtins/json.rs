//! `JSON`: `parse` with a reviver, and `stringify` with `toJSON`, a replacer function or
//! property list, and a gap. All three walks keep the values they are inside on a stack of
//! their own, not on the Rust stack, so that any nesting the heap holds parses and prints.

use luna_js_num::Form;
use std::collections::HashSet;

use super::annex_b::hex;
use super::{arg, number};
use crate::atom::{Atom, Key, Name};
use crate::heap::{Ref, Value};
use crate::limits::Terminated;
use crate::object::{Call, Class, Completion, Descriptor, Flags, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};
use crate::string::{CodeUnits, JsString, StringBuilder};

pub(super) fn install(rt: &mut Runtime) {
    let json = rt.new_object();
    rt.set_intrinsic(Intrinsic::Json, json.clone().into());
    rt.methods(&json, &[("parse", 2, parse), ("stringify", 3, stringify)]);
    let tag = rt.string("JSON").into();
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    rt.define(&json, &key, tag, Flags::CONFIGURABLE);
}

/// Checks, as a list the walk keeps grows by 4,096, that `bytes` more fit under the memory
/// cap.
fn fits(rt: &mut Runtime, count: usize, bytes: usize) -> Result<(), Exception> {
    match !count.is_multiple_of(4096) || rt.fits((count * bytes) as u64) {
        true => Ok(()),
        false => Err(Exception::terminated(Terminated::Memory)),
    }
}

/// The own enumerable string keys of `object`, in order.
fn enumerable_keys(rt: &mut Runtime, object: &Object) -> Result<Vec<Name>, Exception> {
    let mut keys = Vec::new();
    for key in rt.own_property_keys(object)? {
        rt.charge(1)?;
        if matches!(rt.atoms.key(key.atom()), Key::Symbol(_)) {
            continue;
        }
        let own = rt.get_own_property(object, key.atom())?;
        if own.is_some_and(|own| own.enumerable == Some(true)) {
            keys.push(key);
        }
    }
    Ok(keys)
}

/// The value of the JSON text `text`, as `JSON.parse` without a reviver gives it.
pub(crate) fn parse_text(rt: &mut Runtime, text: &JsString) -> Completion {
    rt.charge(text.len() as u64 / 64)?;
    match text.code_units() {
        CodeUnits::Latin1(units) => Parser { units, at: 0 }.text(rt),
        CodeUnits::Utf16(units) => Parser { units, at: 0 }.text(rt),
    }
}

fn parse(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let text = rt.to_string(&arg(args, 0))?;
    let value = parse_text(rt, &text)?;
    let reviver = arg(args, 1);
    if !rt.is_callable(&reviver) {
        return Ok(value);
    }
    let root = rt.new_object();
    let key = rt.name("");
    rt.create_data_property(&root, &key, value)?;
    internalize(rt, root, key, &reviver)
}

/// A JSON text's code units, read from `at` on.
struct Parser<'a, T> {
    units: &'a [T],
    at: usize,
}

/// An array or object the parser is inside: the elements so far, or the object and the key
/// of the member being read.
enum Open {
    Array(Vec<Value>),
    Object(Object, Name),
}

impl<T: Copy + Into<u16> + luna_js_num::Unit> Parser<'_, T> {
    /// The code unit at `at` if it is ASCII, 0x80 for any other, `None` at the end.
    fn peek(&self) -> Option<u8> {
        let unit: u16 = (*self.units.get(self.at)?).into();
        Some(u8::try_from(unit).ok().filter(u8::is_ascii).unwrap_or(0x80))
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b'\t' | b'\n' | b'\r' | b' ')) {
            self.at += 1;
        }
    }

    fn error(&self, rt: &mut Runtime) -> Exception {
        let message = match self.units.get(self.at) {
            Some(unit) => {
                let unit: u16 = (*unit).into();
                let shown = char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER);
                format!("JSON.parse: unexpected character {shown:?} at {}", self.at)
            }
            None => "JSON.parse: unexpected end of the text".to_string(),
        };
        rt.syntax_error(&message)
    }

    /// The whole text: one value, with white space around it.
    fn text(&mut self, rt: &mut Runtime) -> Completion {
        let mut open: Vec<Open> = Vec::new();
        // The elements of every open array, together.
        let mut held = 0;
        loop {
            // A unit for each value and each member.
            rt.charge(1)?;
            self.skip_space();
            let mut value = match self.peek() {
                Some(b'{') => {
                    self.at += 1;
                    self.skip_space();
                    let object = rt.new_object();
                    if !self.eat(b'}') {
                        let key = self.key(rt)?;
                        open.push(Open::Object(object, key));
                        fits(rt, open.len(), 64)?;
                        continue;
                    }
                    object.into()
                }
                Some(b'[') => {
                    self.at += 1;
                    self.skip_space();
                    if !self.eat(b']') {
                        open.push(Open::Array(Vec::new()));
                        fits(rt, open.len(), 64)?;
                        continue;
                    }
                    rt.new_array(Vec::new()).into()
                }
                _ => self.scalar(rt)?,
            };
            // The value is a member of what is open, and may close it.
            loop {
                self.skip_space();
                match open.last_mut() {
                    None if self.at == self.units.len() => return Ok(value),
                    None => return Err(self.error(rt)),
                    Some(Open::Array(elements)) => {
                        elements.push(value);
                        held += 1;
                        fits(rt, held, 8)?;
                        if self.eat(b',') {
                            break;
                        }
                        if !self.eat(b']') {
                            return Err(self.error(rt));
                        }
                        let Some(Open::Array(elements)) = open.pop() else {
                            unreachable!("the array just read")
                        };
                        held -= elements.len();
                        value = rt.new_array(elements).into();
                    }
                    Some(Open::Object(object, key)) => {
                        rt.create_data_property(object, key, value)?;
                        if self.eat(b',') {
                            self.skip_space();
                            *key = self.key(rt)?;
                            break;
                        }
                        if !self.eat(b'}') {
                            return Err(self.error(rt));
                        }
                        let Some(Open::Object(object, _)) = open.pop() else {
                            unreachable!("the object just read")
                        };
                        value = object.into();
                    }
                }
            }
        }
    }

    /// A member's key and the `:` after it.
    fn key(&mut self, rt: &mut Runtime) -> Result<Name, Exception> {
        if !self.eat(b'"') {
            return Err(self.error(rt));
        }
        let key = self.string(rt)?;
        self.skip_space();
        if !self.eat(b':') {
            return Err(self.error(rt));
        }
        Ok(rt.intern(&key))
    }

    /// A string, a number, `true`, `false` or `null`.
    fn scalar(&mut self, rt: &mut Runtime) -> Completion {
        let literal = |parser: &mut Self, word: &[u8], value: Value| {
            let end = parser.at + word.len();
            let same = parser.units.get(parser.at..end).is_some_and(|units| {
                units
                    .iter()
                    .zip(word)
                    .all(|(unit, byte)| (*unit).into() == u16::from(*byte))
            });
            parser.at = if same { end } else { parser.at };
            same.then_some(value)
        };
        let value = match self.peek() {
            Some(b'"') => {
                self.at += 1;
                return self.string(rt).map(Value::from);
            }
            Some(b'-' | b'0'..=b'9') => return self.number(rt),
            Some(b't') => literal(self, b"true", Value::boolean(true)),
            Some(b'f') => literal(self, b"false", Value::boolean(false)),
            Some(b'n') => literal(self, b"null", Value::NULL),
            _ => None,
        };
        value.ok_or_else(|| self.error(rt))
    }

    /// A string's characters after its opening quote, and the closing quote.
    fn string(&mut self, rt: &mut Runtime) -> Result<JsString, Exception> {
        let mut builder = StringBuilder::new();
        loop {
            let Some(unit) = self.units.get(self.at).map(|unit| (*unit).into()) else {
                return Err(self.error(rt));
            };
            match unit {
                0x22 => break,
                0x00..=0x1F => return Err(self.error(rt)),
                0x5C => {
                    self.at += 1;
                    let escaped = match self.peek() {
                        Some(byte @ (b'"' | b'\\' | b'/')) => u16::from(byte),
                        Some(b'b') => 0x08,
                        Some(b'f') => 0x0C,
                        Some(b'n') => 0x0A,
                        Some(b'r') => 0x0D,
                        Some(b't') => 0x09,
                        Some(b'u') => {
                            let digits = self.units.get(self.at + 1..self.at + 5);
                            let digits: Option<Vec<u16>> = digits
                                .map(|digits| digits.iter().map(|unit| (*unit).into()).collect());
                            let Some(unit) = digits.and_then(|digits| hex(&digits)) else {
                                return Err(self.error(rt));
                            };
                            self.at += 4;
                            unit
                        }
                        _ => return Err(self.error(rt)),
                    };
                    builder.push(escaped);
                }
                unit => builder.push(unit),
            }
            self.at += 1;
        }
        self.at += 1;
        rt.string_room(builder.len(), builder.is_latin1())?;
        Ok(builder.finish(&mut rt.heap))
    }

    fn digits(&mut self) -> bool {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at > start
    }

    /// A number: `-`, an integer without a leading zero, a fraction, an exponent.
    fn number(&mut self, rt: &mut Runtime) -> Completion {
        let start = self.at;
        self.eat(b'-');
        let integer = match self.peek() {
            Some(b'0') => self.eat(b'0'),
            _ => self.digits(),
        };
        let fraction = !self.eat(b'.') || self.digits();
        let exponent = !matches!(self.peek(), Some(b'e' | b'E')) || {
            self.at += 1;
            let _ = self.eat(b'+') || self.eat(b'-');
            self.digits()
        };
        if !(integer && fraction && exponent) {
            return Err(self.error(rt));
        }
        let units = &self.units[start..self.at];
        Ok(number(luna_js_num::string_to_number(units)))
    }
}

/// A value the reviver walk is inside: where it is, and the keys of its members.
struct Walk {
    holder: Object,
    key: Name,
    value: Value,
    members: Members,
    next: u64,
}

/// The members of a value: an array's indices up to its length, an object's keys, counted
/// while the walk calls back into the script, or the keys of the property list `stringify`
/// was given.
enum Members {
    Indices(u64),
    Keys { keys: Vec<Name>, _room: Ref<Room> },
    Listed,
}

impl Members {
    /// The own enumerable string keys of `object`.
    fn keys(rt: &mut Runtime, object: &Object) -> Result<Members, Exception> {
        let keys = enumerable_keys(rt, object)?;
        let room = rt.room(keys.len() as u64 * Room::KEY)?;
        Ok(Members::Keys { keys, _room: room })
    }
}

impl Walk {
    fn start(rt: &mut Runtime, holder: Object, key: Name) -> Result<Walk, Exception> {
        let value = rt.get(&holder, key.atom(), &holder.clone().into())?;
        let members = match value.to_ref::<JsObject>() {
            Some(object) if rt.is_array(&value)? => Members::Indices(rt.length_of(&object)?),
            Some(object) => Members::keys(rt, &object)?,
            None => Members::Indices(0),
        };
        let next = 0;
        Ok(Walk {
            holder,
            key,
            value,
            members,
            next,
        })
    }

    /// The key of the next member, if one is left.
    fn next_key(&mut self, rt: &mut Runtime) -> Option<Name> {
        let key = match &self.members {
            Members::Indices(length) => (self.next < *length).then(|| rt.index_key(self.next)),
            Members::Keys { keys, .. } => keys.get(self.next as usize).cloned(),
            // The reviver walk has no property list.
            Members::Listed => None,
        };
        self.next += 1;
        key
    }
}

/// ECMA-262's InternalizeJSONProperty from `holder[key]` down: each member before the
/// value it is in, a member the reviver returns `undefined` for deleted.
fn internalize(rt: &mut Runtime, holder: Object, key: Name, reviver: &Value) -> Completion {
    let mut walks = vec![Walk::start(rt, holder, key)?];
    loop {
        let walk = walks.last_mut().expect("the walk is inside a value");
        if let Some(key) = walk.next_key(rt) {
            let holder = walk
                .value
                .to_ref::<JsObject>()
                .expect("a value with members");
            walks.push(Walk::start(rt, holder, key)?);
            fits(rt, walks.len(), 64)?;
            continue;
        }
        let done = walks.pop().expect("the walk is inside a value");
        let name = rt.key_string(&done.key).into();
        let revived = rt.call(reviver, &done.holder.clone().into(), &[name, done.value])?;
        if walks.is_empty() {
            return Ok(revived);
        }
        match revived.is_undefined() {
            true => rt.delete(&done.holder, done.key.atom()).map(drop)?,
            false => {
                let descriptor = Descriptor::data(revived, Flags::ALL);
                rt.define_own_property(&done.holder, &done.key, &descriptor)
                    .map(drop)?;
            }
        }
    }
}

/// What `stringify` was given and what it has written.
struct Stringify {
    replacer: Option<Value>,
    list: Option<Vec<Name>>,
    /// The property list, counted while the walk calls back into the script.
    listed: Option<Ref<Room>>,
    gap: JsString,
    out: StringBuilder,
    /// The bits of each object the walk is inside, to find a cycle.
    open: HashSet<u64>,
    /// How much of `out` was charged for and checked.
    checked: usize,
}

/// An array or object `stringify` is inside.
struct Frame {
    object: Object,
    array: bool,
    members: Members,
    next: u64,
    written: usize,
}

fn stringify(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (value, replacer) = (arg(args, 0), arg(args, 1));
    let mut state = Stringify {
        replacer: None,
        list: None,
        listed: None,
        gap: rt.string(""),
        out: StringBuilder::new(),
        open: HashSet::new(),
        checked: 0,
    };
    if rt.is_callable(&replacer) {
        state.replacer = Some(replacer);
    } else if let Some(array) = replacer.to_ref::<JsObject>()
        && rt.is_array(&replacer)?
    {
        let list = property_list(rt, &array)?;
        state.listed = Some(rt.room(list.len() as u64 * Room::KEY)?);
        state.list = Some(list);
    }
    state.gap = gap(rt, &arg(args, 2))?;
    let wrapper = rt.new_object();
    let key = rt.name("");
    rt.create_data_property(&wrapper, &key, value)?;
    let value = state.prepare(rt, &wrapper, &key)?;
    let mut frames = match state.write(rt, value)? {
        Written::Nothing => return Ok(Value::UNDEFINED),
        Written::Done => Vec::new(),
        Written::Open(frame) => vec![frame],
    };
    while !frames.is_empty() {
        let depth = frames.len();
        let frame = frames.last_mut().expect("a frame");
        let (object, array) = (frame.object.clone(), frame.array);
        let key = match &frame.members {
            Members::Indices(length) => (frame.next < *length).then(|| rt.index_key(frame.next)),
            Members::Keys { keys, .. } => keys.get(frame.next as usize).cloned(),
            Members::Listed => state.listed(frame.next),
        };
        frame.next += 1;
        let Some(key) = key else {
            let frame = frames.pop().expect("a frame");
            if frame.written > 0 && !state.gap.is_empty() {
                state.indent(frames.len());
            }
            state.out.push_str(if array { "]" } else { "}" });
            state.grown(rt)?;
            state.open.remove(&Value::from(frame.object).bits());
            continue;
        };
        rt.charge(1)?;
        let value = state.prepare(rt, &object, &key)?;
        let skipped = !array && !state.serializable(rt, &value);
        if skipped {
            continue;
        }
        let frame = frames.last_mut().expect("a frame");
        let first = frame.written == 0;
        frame.written += 1;
        if !first {
            state.out.push_str(",");
        }
        if !state.gap.is_empty() {
            state.indent(depth);
        }
        if !array {
            let name = rt.key_string(&key);
            state.quote(rt, &name)?;
            state
                .out
                .push_str(if state.gap.is_empty() { ":" } else { ": " });
        }
        match state.write(rt, value)? {
            Written::Nothing => state.out.push_str("null"),
            Written::Done => {}
            Written::Open(frame) => {
                frames.push(frame);
                fits(rt, frames.len(), 64)?;
            }
        }
        state.grown(rt)?;
    }
    super::string::room(rt, state.out.len(), state.out.is_latin1())?;
    Ok(state.out.finish(&mut rt.heap).into())
}

/// What writing a value did.
enum Written {
    /// Nothing: the value is `undefined`, a symbol or a function.
    Nothing,
    Done,
    /// It opened an array or an object, whose members come next.
    Open(Frame),
}

/// The keys a replacer array names: its strings and numbers, and those its String and
/// Number objects hold, each once, in its order.
fn property_list(rt: &mut Runtime, array: &Object) -> Result<Vec<Name>, Exception> {
    let length = rt.length_of(array)?;
    let mut list: Vec<Name> = Vec::new();
    let mut listed = HashSet::new();
    for index in 0..length {
        rt.charge(1)?;
        let item = rt.element(array, index)?;
        let wrapped = rt.heap.payload::<JsObject>(&item).map(JsObject::class);
        let named = JsString::from_value(&item).is_some()
            || item.as_number().is_some()
            || matches!(wrapped, Some(Class::String(_) | Class::Number(_)));
        if !named {
            continue;
        }
        let text = rt.to_string(&item)?;
        let key = rt.intern(&text);
        if listed.insert(key.atom()) {
            list.push(key);
            fits(rt, list.len(), 32)?;
        }
    }
    Ok(list)
}

/// The gap `space` gives: up to ten spaces for a number, the first ten code units of a
/// string, Number and String objects read as their values.
fn gap(rt: &mut Runtime, space: &Value) -> Result<JsString, Exception> {
    let space = match rt.heap.payload::<JsObject>(space).map(JsObject::class) {
        Some(Class::Number(_)) => Value::number(rt.to_number(space)?),
        Some(Class::String(_)) => rt.to_string(space)?.into(),
        _ => space.clone(),
    };
    if space.as_number().is_some() {
        let count = rt.to_integer_or_infinity(&space)?.clamp(0.0, 10.0) as usize;
        return Ok(rt.string(&" ".repeat(count)));
    }
    match JsString::from_value(&space) {
        Some(text) if text.len() > 10 => Ok(text.slice(&mut rt.heap, 0, 10)),
        Some(text) => Ok(text),
        None => Ok(rt.string("")),
    }
}

impl Stringify {
    /// The value of `holder[key]` as SerializeJSONProperty writes it: after `toJSON`, the
    /// replacer, and with a Number, String, Boolean or BigInt object read as its value.
    fn prepare(&mut self, rt: &mut Runtime, holder: &Object, key: &Name) -> Completion {
        let holder_value: Value = holder.clone().into();
        let mut value = rt.get(holder, key.atom(), &holder_value)?;
        let name = rt.key_string(key);
        if value.to_ref::<JsObject>().is_some()
            || crate::bigint::BigInt::from_value(&value).is_some()
        {
            let to_json_key = rt.name("toJSON");
            let to_json = rt.get_v(&value, to_json_key.atom())?;
            if rt.is_callable(&to_json) {
                value = rt.call(&to_json, &value, &[name.clone().into()])?;
            }
        }
        if let Some(replacer) = &self.replacer {
            value = rt.call(replacer, &holder_value, &[name.into(), value])?;
        }
        let class = rt.heap.payload::<JsObject>(&value).map(JsObject::class);
        Ok(match class {
            Some(Class::Number(_)) => Value::number(rt.to_number(&value)?),
            Some(Class::String(_)) => rt.to_string(&value)?.into(),
            Some(Class::Boolean(inner) | Class::BigInt(inner)) => inner.clone(),
            _ => value,
        })
    }

    /// Whether `value` writes something: it is not `undefined`, a symbol or a function.
    fn serializable(&self, rt: &Runtime, value: &Value) -> bool {
        let symbol = crate::atom::Symbol::from_value(value).is_some();
        !(value.is_undefined() || symbol || rt.is_callable(value))
    }

    fn write(&mut self, rt: &mut Runtime, value: Value) -> Result<Written, Exception> {
        if !self.serializable(rt, &value) {
            return Ok(Written::Nothing);
        }
        if value.is_null() {
            self.out.push_str("null");
        } else if let Some(boolean) = value.as_boolean() {
            self.out.push_str(if boolean { "true" } else { "false" });
        } else if let Some(string) = JsString::from_value(&value) {
            self.quote(rt, &string)?;
        } else if let Some(number) = value.as_number() {
            match number.is_finite() {
                true => self.out.push_str(&rt.number_text(number, Form::Shortest)?),
                false => self.out.push_str("null"),
            }
        } else if let Some(object) = value.to_ref::<JsObject>() {
            if !self.open.insert(value.bits()) {
                return Err(rt.type_error("JSON.stringify: the value refers to itself"));
            }
            let array = rt.is_array(&value)?;
            let members = match (array, &self.list) {
                (true, _) => Members::Indices(rt.length_of(&object)?),
                (false, Some(_)) => Members::Listed,
                (false, None) => Members::keys(rt, &object)?,
            };
            self.out.push_str(if array { "[" } else { "{" });
            let (next, written) = (0, 0);
            return Ok(Written::Open(Frame {
                object,
                array,
                members,
                next,
                written,
            }));
        } else {
            return Err(rt.type_error("JSON.stringify: a BigInt has no JSON form"));
        }
        Ok(Written::Done)
    }

    /// The key at `index` of the property list.
    fn listed(&self, index: u64) -> Option<Name> {
        self.list.as_ref()?.get(index as usize).cloned()
    }

    /// A new line, and the gap `depth` times.
    fn indent(&mut self, depth: usize) {
        self.out.push_str("\n");
        (0..depth).for_each(|_| self.out.push_string(&self.gap));
    }

    /// ECMA-262's QuoteJSONString: a lone surrogate written as an escape.
    fn quote(&mut self, rt: &mut Runtime, string: &JsString) -> Result<(), Exception> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        self.out.push_str("\"");
        let mut index = 0;
        while index < string.len() {
            let unit = string.unit(index).expect("an index inside");
            let next = string.unit(index + 1);
            match unit {
                0x08 => self.out.push_str("\\b"),
                0x09 => self.out.push_str("\\t"),
                0x0A => self.out.push_str("\\n"),
                0x0C => self.out.push_str("\\f"),
                0x0D => self.out.push_str("\\r"),
                0x22 => self.out.push_str("\\\""),
                0x5C => self.out.push_str("\\\\"),
                0xD800..=0xDBFF if next.is_some_and(|next| (0xDC00..=0xDFFF).contains(&next)) => {
                    self.out.push(unit);
                    self.out.push(next.expect("the trailing surrogate"));
                    index += 1;
                }
                0x00..=0x1F | 0xD800..=0xDFFF => {
                    self.out.push_str("\\u");
                    for shift in [12, 8, 4, 0] {
                        self.out
                            .push(u16::from(HEX[usize::from(unit >> shift) & 15]));
                    }
                }
                unit => self.out.push(unit),
            }
            index += 1;
            if index.is_multiple_of(4096) {
                self.grown(rt)?;
            }
        }
        self.out.push_str("\"");
        Ok(())
    }

    /// As the text grows by 4,096 code units: a unit of fuel per 64 bytes, and a check that
    /// a string of its length may be made.
    fn grown(&mut self, rt: &mut Runtime) -> Result<(), Exception> {
        let length = self.out.len();
        if length >= self.checked + 4096 {
            rt.string_room(length, self.out.is_latin1())?;
            rt.charge((length - self.checked) as u64 / 64)?;
            self.checked = length;
        }
        Ok(())
    }
}

impl Runtime {
    /// `JSON.stringify(value)`, as the current realm's `JSON` gives it: a string, or
    /// `undefined` for a value that has no JSON text.
    pub fn json_stringify(&mut self, value: &Value) -> Completion {
        let realm = self.realm();
        let mut call = Call {
            rt: self,
            realm,
            data: Value::UNDEFINED,
            new_target: Value::UNDEFINED,
        };
        stringify(&mut call, Value::UNDEFINED, std::slice::from_ref(value))
    }
}
