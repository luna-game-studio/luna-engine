//! ECMA-262's abstract operations on values: the conversions, the comparisons, and reading
//! and writing a property of any value.

use std::cmp::Ordering;

use super::bigint::{Numeric, bigint_equal};
use crate::atom::{Atom, Key, Name, Symbol};
use crate::bigint::BigInt;
use crate::heap::Value;
use crate::limits::{BYTES_PER_UNIT, LIMB_OPS_PER_UNIT, MAX_STRING_LENGTH, Terminated};
use crate::object::{Class, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::{JsString, STRING_SIZE, StringBuilder, comparison_units};
use luna_js_num::Form;

/// The first 64 code units of `string` as text, a pair of surrogates kept whole or left
/// out, and `...` when that is not all of it.
pub(crate) fn shown(string: &JsString) -> (String, &'static str) {
    const SHOWN: usize = 64;
    let mut units: Vec<u16> = string.units().take(SHOWN + 1).collect();
    if units.len() <= SHOWN {
        return (String::from_utf16_lossy(&units), "");
    }
    let split =
        (0xD800..0xDC00).contains(&units[SHOWN - 1]) && (0xDC00..0xE000).contains(&units[SHOWN]);
    units.truncate(if split { SHOWN - 1 } else { SHOWN });
    (String::from_utf16_lossy(&units), "...")
}

/// What a conversion to a primitive prefers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    Default,
    Number,
    String,
}

/// ECMA-262's types of values, as `==` tells them apart.
#[derive(PartialEq, Eq)]
enum Type {
    Undefined,
    Null,
    Boolean,
    Number,
    String,
    Symbol,
    BigInt,
    Object,
}

fn type_of(value: &Value) -> Type {
    if value.as_number().is_some() {
        Type::Number
    } else if value.as_boolean().is_some() {
        Type::Boolean
    } else if value.is_null() {
        Type::Null
    } else if value.is::<JsObject>() {
        Type::Object
    } else if JsString::from_value(value).is_some() {
        Type::String
    } else if Symbol::from_value(value).is_some() {
        Type::Symbol
    } else if value.is::<BigInt>() {
        Type::BigInt
    } else {
        Type::Undefined
    }
}

/// The text of a number, as ECMA-262's Number::toString gives it in radix 10.
pub fn number_to_string(number: f64) -> String {
    luna_js_num::number_to_string(number)
}

/// Whether `unit` is white space or a line terminator to `trim` and to a number's text.
pub fn is_white_space(unit: u16) -> bool {
    luna_js_num::is_white_space(unit)
}

/// The number a string converts to: ECMA-262's StringToNumber.
pub fn string_to_number(string: &JsString) -> f64 {
    luna_js_num::string_to_number(&string.units().collect::<Vec<u16>>())
}

impl Runtime {
    /// A string of `text`.
    pub fn string(&mut self, text: &str) -> JsString {
        JsString::from_str(&mut self.heap, text)
    }

    /// The string a predefined name is.
    pub(crate) fn name_string(&self, atom: Atom) -> JsString {
        match self.atoms.key(atom) {
            Key::String(string) => string.clone(),
            _ => panic!("the atom is a string's"),
        }
    }

    /// What `value` reads as in a message: a string's first 64 code units, a symbol by its
    /// description cut as short, a BigInt of up to 128 bits, a longer one only by its type.
    pub(crate) fn show(&self, value: &Value) -> String {
        if let Some(string) = JsString::from_value(value) {
            let (text, cut) = shown(&string);
            return format!("{text:?}{cut}");
        }
        if let Some(symbol) = Symbol::from_value(value) {
            let (text, cut) = symbol.description().map_or_else(Default::default, shown);
            return format!("Symbol({text}{cut})");
        }
        if let Some(big) = BigInt::from_value(value) {
            return match big.limb_count() <= 2 {
                true => format!("{}n", crate::bigint::to_string(&big.limbs(), 10)),
                false => "a BigInt".to_string(),
            };
        }
        match value.as_number() {
            Some(number) => number_to_string(number),
            None if value.is::<JsObject>() => format!("an {}", self.describe(self.type_of(value))),
            None => format!("{value:?}"),
        }
    }

    /// ToBoolean.
    pub fn to_boolean(&self, value: &Value) -> bool {
        if let Some(number) = value.as_number() {
            return number != 0.0 && !number.is_nan();
        }
        if let Some(string) = JsString::from_value(value) {
            return !string.is_empty();
        }
        if let Some(big) = BigInt::from_value(value) {
            return !big.is_zero();
        }
        value
            .as_boolean()
            .unwrap_or(!value.is_undefined() && !value.is_null())
    }

    /// ToPrimitive: `value` itself unless it is an object, which is asked through its
    /// `Symbol.toPrimitive` method, or else its `valueOf` and `toString`.
    pub fn to_primitive(&mut self, value: &Value, hint: Hint) -> Result<Value, Exception> {
        let Some(object) = value.to_ref::<JsObject>() else {
            return Ok(value.clone());
        };
        let exotic = self.get(&object, Atom::SYMBOL_TO_PRIMITIVE, value)?;
        if !exotic.is_undefined() && !exotic.is_null() {
            let hint = match hint {
                Hint::Default => Atom::DEFAULT,
                Hint::Number => Atom::NUMBER,
                Hint::String => Atom::STRING,
            };
            let hint = self.name_string(hint).into();
            let result = self.call(&exotic, value, &[hint])?;
            return match result.is::<JsObject>() {
                true => Err(self.type_error("Symbol.toPrimitive returned an object")),
                false => Ok(result),
            };
        }
        self.ordinary_to_primitive(&object, hint)
    }

    /// OrdinaryToPrimitive: the object's `valueOf` and `toString`, in the order `hint` asks.
    pub(crate) fn ordinary_to_primitive(
        &mut self,
        object: &Object,
        hint: Hint,
    ) -> Result<Value, Exception> {
        let value: Value = object.clone().into();
        let value = &value;
        let methods = match hint {
            Hint::String => [Atom::TO_STRING, Atom::VALUE_OF],
            _ => [Atom::VALUE_OF, Atom::TO_STRING],
        };
        for method in methods {
            let method = self.get(object, method, value)?;
            if self.is_callable(&method) {
                let result = self.call(&method, value, &[])?;
                if !result.is::<JsObject>() {
                    return Ok(result);
                }
            }
        }
        Err(self.type_error("cannot convert an object to a primitive value"))
    }

    /// ToNumber.
    pub fn to_number(&mut self, value: &Value) -> Result<f64, Exception> {
        if let Some(number) = value.as_number() {
            return Ok(number);
        }
        match type_of(value) {
            Type::Undefined => Ok(f64::NAN),
            Type::Null => Ok(0.0),
            Type::Boolean => Ok(f64::from(u8::from(value.as_boolean() == Some(true)))),
            Type::String => {
                let string = JsString::from_value(value).expect("a string");
                self.charge(string.len() as u64)?;
                self.number_reading_room(string.len())?;
                Ok(string_to_number(&string))
            }
            Type::Symbol => Err(self.type_error("cannot convert a symbol to a number")),
            Type::BigInt => Err(self.type_error("cannot convert a BigInt to a number")),
            Type::Object | Type::Number => {
                let primitive = self.to_primitive(value, Hint::Number)?;
                self.to_number(&primitive)
            }
        }
    }

    /// `x` written in `form`, charged a unit for each 128 limb operations of the big numbers
    /// that took: nothing for most Numbers.
    pub(crate) fn number_text(&mut self, x: f64, form: Form) -> Result<String, Exception> {
        let (text, work) = luna_js_num::number_text(x, form);
        self.charge(work / LIMB_OPS_PER_UNIT)?;
        Ok(text)
    }

    /// Room under the memory cap for the copies reading a number from `length` code units
    /// makes: the units, their ASCII bytes and the digits, four bytes a unit.
    pub(crate) fn number_reading_room(&mut self, length: usize) -> Result<(), Exception> {
        match self.fits(4 * length as u64) {
            true => Ok(()),
            false => Err(Exception::terminated(Terminated::Memory)),
        }
    }

    /// ToString.
    pub fn to_string(&mut self, value: &Value) -> Result<JsString, Exception> {
        if let Some(string) = JsString::from_value(value) {
            return Ok(string);
        }
        if let Some(number) = value.as_number() {
            let text = self.number_text(number, Form::Shortest)?;
            return Ok(self.string(&text));
        }
        let fixed = match type_of(value) {
            Type::Undefined => Atom::UNDEFINED,
            Type::Null => Atom::NULL,
            Type::Boolean if value.as_boolean() == Some(true) => Atom::TRUE,
            Type::Boolean => Atom::FALSE,
            Type::Symbol => return Err(self.type_error("cannot convert a symbol to a string")),
            Type::BigInt => {
                let big = BigInt::from_value(value).expect("a BigInt");
                return self.bigint_to_string(&big, 10);
            }
            _ => {
                let primitive = self.to_primitive(value, Hint::String)?;
                return self.to_string(&primitive);
            }
        };
        Ok(self.name_string(fixed))
    }

    /// ToPropertyKey.
    pub fn to_property_key(&mut self, value: &Value) -> Result<Name, Exception> {
        if let Some(number) = value.as_number() {
            let index = number as u32;
            if f64::from(index) == number
                && let Some(name) = Name::index(index)
            {
                return Ok(name);
            }
        }
        let key = self.to_primitive(value, Hint::String)?;
        if let Some(symbol) = Symbol::from_value(&key) {
            return Ok(symbol.name());
        }
        let string = self.to_string(&key)?;
        Ok(self.intern(&string))
    }

    /// The object property lookups on a primitive start from.
    fn primitive_proto(&self, value: &Value) -> Object {
        let proto = self.intrinsic(match type_of(value) {
            Type::Boolean => Intrinsic::BooleanPrototype,
            Type::String => Intrinsic::StringPrototype,
            Type::Symbol => Intrinsic::SymbolPrototype,
            Type::Number => Intrinsic::NumberPrototype,
            Type::BigInt => Intrinsic::BigIntPrototype,
            _ => Intrinsic::ObjectPrototype,
        });
        proto.to_ref().expect("the realm has the prototype")
    }

    /// ToObject.
    pub fn to_object(&mut self, value: &Value) -> Result<Object, Exception> {
        if let Some(object) = value.to_ref::<JsObject>() {
            return Ok(object);
        }
        if let Some(string) = JsString::from_value(value) {
            let proto = self.intrinsic(Intrinsic::StringPrototype);
            return Ok(self.string_object(&proto, string));
        }
        let class = match type_of(value) {
            Type::Boolean => Class::Boolean(value.clone()),
            Type::Number => Class::Number(value.clone()),
            Type::Symbol => Class::Symbol(value.clone()),
            Type::BigInt => Class::BigInt(value.clone()),
            _ => {
                let message = format!("cannot convert {} to an object", self.show(value));
                return Err(self.type_error(&message));
            }
        };
        let proto = self.primitive_proto(value).into();
        Ok(self.alloc_object(&proto, Vec::new(), Vec::new(), class))
    }

    /// What `typeof` gives: the predefined name of the string.
    pub fn type_of(&self, value: &Value) -> Atom {
        match type_of(value) {
            Type::Undefined => Atom::UNDEFINED,
            Type::Null => Atom::OBJECT,
            Type::Boolean => Atom::BOOLEAN,
            Type::Number => Atom::NUMBER,
            Type::String => Atom::STRING,
            Type::Symbol => Atom::SYMBOL,
            Type::BigInt => Atom::BIGINT,
            Type::Object if self.is_callable(value) => Atom::FUNCTION,
            Type::Object => Atom::OBJECT,
        }
    }

    /// IsStrictlyEqual: `===`. Comparing two long strings is owed as fuel.
    pub fn strictly_equal(&mut self, a: &Value, b: &Value) -> bool {
        self.owed += comparison_units(a, b, false);
        match (a.as_number(), b.as_number()) {
            (Some(x), Some(y)) => x == y,
            (None, None) => match (JsString::from_value(a), JsString::from_value(b)) {
                (Some(x), Some(y)) => x == y,
                _ => match (BigInt::from_value(a), BigInt::from_value(b)) {
                    (Some(x), Some(y)) => bigint_equal(&x, &y),
                    _ => a.bits() == b.bits(),
                },
            },
            _ => false,
        }
    }

    /// IsLooselyEqual: `==`.
    pub fn loosely_equal(&mut self, a: &Value, b: &Value) -> Result<bool, Exception> {
        let (left, right) = (type_of(a), type_of(b));
        if left == right {
            return Ok(self.strictly_equal(a, b));
        }
        let nullish = |kind: &Type| matches!(kind, Type::Undefined | Type::Null);
        Ok(match (&left, &right) {
            _ if nullish(&left) || nullish(&right) => nullish(&left) && nullish(&right),
            (Type::Number, Type::String) | (Type::String, Type::Number) => {
                self.to_number(a)? == self.to_number(b)?
            }
            (Type::BigInt, Type::String | Type::Number) => {
                let big = BigInt::from_value(a).expect("a BigInt");
                self.bigint_compare(&big, b)? == Some(Ordering::Equal)
            }
            (Type::String | Type::Number, Type::BigInt) => {
                let big = BigInt::from_value(b).expect("a BigInt");
                self.bigint_compare(&big, a)? == Some(Ordering::Equal)
            }
            (Type::Boolean, _) => {
                let number = Value::number(self.to_number(a)?);
                self.loosely_equal(&number, b)?
            }
            (_, Type::Boolean) => {
                let number = Value::number(self.to_number(b)?);
                self.loosely_equal(a, &number)?
            }
            (Type::Object, _) => {
                let primitive = self.to_primitive(a, Hint::Default)?;
                self.loosely_equal(&primitive, b)?
            }
            (_, Type::Object) => {
                let primitive = self.to_primitive(b, Hint::Default)?;
                self.loosely_equal(a, &primitive)?
            }
            _ => false,
        })
    }

    /// ECMA-262's IsLessThan: whether `a < b`, or `None` when one of them is NaN. `a` is
    /// converted first unless `left_first` is false.
    pub fn less_than(
        &mut self,
        a: &Value,
        b: &Value,
        left_first: bool,
    ) -> Result<Option<bool>, Exception> {
        if let (Some(x), Some(y)) = (a.as_int32(), b.as_int32()) {
            return Ok(Some(x < y));
        }
        let (a, b) = if left_first {
            let a = self.to_primitive(a, Hint::Number)?;
            (a, self.to_primitive(b, Hint::Number)?)
        } else {
            let b = self.to_primitive(b, Hint::Number)?;
            (self.to_primitive(a, Hint::Number)?, b)
        };
        if let (Some(x), Some(y)) = (JsString::from_value(&a), JsString::from_value(&b)) {
            self.charge(comparison_units(&a, &b, true))?;
            return Ok(Some(x < y));
        }
        if let Some(big) = BigInt::from_value(&a)
            && JsString::from_value(&b).is_some()
        {
            return Ok(self.bigint_compare(&big, &b)?.map(Ordering::is_lt));
        }
        if let Some(big) = BigInt::from_value(&b)
            && JsString::from_value(&a).is_some()
        {
            return Ok(self.bigint_compare(&big, &a)?.map(Ordering::is_gt));
        }
        let order = match (self.to_numeric(&a)?, self.to_numeric(&b)?) {
            (Numeric::Number(x), Numeric::Number(y)) => x.partial_cmp(&y),
            (Numeric::BigInt(x), Numeric::BigInt(y)) => self.bigint_compare(&x, &y.into())?,
            (Numeric::BigInt(x), Numeric::Number(y)) => crate::bigint::cmp_f64(&x.limbs(), y),
            (Numeric::Number(x), Numeric::BigInt(y)) => {
                crate::bigint::cmp_f64(&y.limbs(), x).map(Ordering::reverse)
            }
        };
        Ok(order.map(Ordering::is_lt))
    }

    /// The two strings one after the other. Copying them is charged a unit of fuel per 64
    /// bytes.
    pub fn concat(&mut self, a: &JsString, b: &JsString) -> Result<JsString, Exception> {
        if a.is_empty() {
            return Ok(b.clone());
        }
        if b.is_empty() {
            return Ok(a.clone());
        }
        let latin1 = a.is_latin1() && b.is_latin1();
        let bytes = self.string_room(a.len() + b.len(), latin1)?;
        self.charge(bytes / BYTES_PER_UNIT)?;
        // shortcut: every concatenation copies both strings; ropes when a gate on string
        // building in loops asks.
        let mut builder = StringBuilder::new();
        builder.push_string(a);
        builder.push_string(b);
        Ok(builder.finish(&mut self.heap))
    }

    /// Checks that a string of `length` code units, a byte each when `latin1`, may be made:
    /// it is not longer than [`MAX_STRING_LENGTH`] and fits under the memory cap. Returns
    /// the bytes its units take.
    pub(crate) fn string_room(&mut self, length: usize, latin1: bool) -> Result<u64, Exception> {
        if length > MAX_STRING_LENGTH {
            return Err(self.range_error("the string would be longer than 2^30 - 1 code units"));
        }
        let bytes = length as u64 * if latin1 { 1 } else { 2 };
        if !self.fits(STRING_SIZE + bytes) {
            return Err(Exception::terminated(Terminated::Memory));
        }
        Ok(bytes)
    }

    /// `a + b`.
    pub fn add(&mut self, a: &Value, b: &Value) -> Result<Value, Exception> {
        let (a, b) = (
            self.to_primitive(a, Hint::Default)?,
            self.to_primitive(b, Hint::Default)?,
        );
        if JsString::from_value(&a).is_some() || JsString::from_value(&b).is_some() {
            let (a, b) = (self.to_string(&a)?, self.to_string(&b)?);
            return Ok(self.concat(&a, &b)?.into());
        }
        self.numeric(crate::bytecode::Op::Add, &a, &b)
    }

    /// An arithmetic or bitwise operator on two values: ToNumeric of each, then Numbers'
    /// or BigInts' operator; a `TypeError` for a Number with a BigInt.
    pub(crate) fn numeric(
        &mut self,
        op: crate::bytecode::Op,
        a: &Value,
        b: &Value,
    ) -> Result<Value, Exception> {
        match (self.to_numeric(a)?, self.to_numeric(b)?) {
            (Numeric::Number(x), Numeric::Number(y)) => Ok(super::number_operator(op, x, y)),
            (Numeric::BigInt(x), Numeric::BigInt(y)) => self.bigint_binary(op, &x, &y),
            _ => Err(self.type_error("cannot mix a BigInt and a Number in arithmetic")),
        }
    }

    /// The property `atom` of any value: GetV.
    pub fn get_v(&mut self, base: &Value, atom: Atom) -> Result<Value, Exception> {
        if let Some(object) = base.to_ref::<JsObject>() {
            return self.get(&object, atom, base);
        }
        if let Some(string) = JsString::from_value(base) {
            if atom == Atom::LENGTH {
                return Ok(crate::object::length_value(string.len() as u32));
            }
            if let Some(unit) = atom.index().and_then(|index| string.unit(index as usize)) {
                return Ok(JsString::from_utf16(&mut self.heap, &[unit]).into());
            }
        }
        if base.is_undefined() || base.is_null() {
            let message = format!("cannot read property '{}' of {base:?}", self.describe(atom));
            return Err(self.type_error(&message));
        }
        let proto = self.primitive_proto(base);
        self.get(&proto, atom, base)
    }

    /// Assigns the property `key` of any value. A refused assignment throws in strict code.
    pub fn set_v(
        &mut self,
        base: &Value,
        key: &Name,
        value: Value,
        strict: bool,
    ) -> Result<(), Exception> {
        let object = match base.to_ref::<JsObject>() {
            Some(object) => object,
            None if base.is_undefined() || base.is_null() => {
                let message = format!(
                    "cannot set property '{}' of {base:?}",
                    self.describe(key.atom())
                );
                return Err(self.type_error(&message));
            }
            None => self.primitive_proto(base),
        };
        if !self.set(&object, key, value, base)? && strict {
            let message = format!("cannot assign to property '{}'", self.describe(key.atom()));
            return Err(self.type_error(&message));
        }
        Ok(())
    }

    /// `value instanceof target`.
    pub fn instance_of(&mut self, value: &Value, target: &Value) -> Result<bool, Exception> {
        // A bound function's test is its target's: a chain of them is walked here, a step
        // at a time, while each uses `Function.prototype[Symbol.hasInstance]`.
        let ordinary = self.intrinsic(Intrinsic::FunctionHasInstance);
        let mut target = target.clone();
        loop {
            let Some(constructor) = target.to_ref::<JsObject>() else {
                return Err(self.type_error("the right-hand side of 'instanceof' is not an object"));
            };
            let method = self.get(&constructor, Atom::SYMBOL_HAS_INSTANCE, &target)?;
            let is_ordinary = method.bits() == ordinary.bits();
            if !is_ordinary && !method.is_undefined() && !method.is_null() {
                let result = self.call(&method, &target, std::slice::from_ref(value))?;
                return Ok(self.to_boolean(&result));
            }
            if !self.is_callable(&target) {
                return match is_ordinary {
                    true => Ok(false),
                    false => {
                        Err(self.type_error("the right-hand side of 'instanceof' is not callable"))
                    }
                };
            }
            match self.bound(&target) {
                Some(bound) => target = bound.target.clone(),
                None => return self.ordinary_has_instance(&target, value),
            }
            self.charge(1)?;
        }
    }

    /// ECMA-262's OrdinaryHasInstance: whether the `prototype` of the function `target` is
    /// in the prototype chain of `value`.
    pub fn ordinary_has_instance(
        &mut self,
        target: &Value,
        value: &Value,
    ) -> Result<bool, Exception> {
        if !self.is_callable(target) {
            return Ok(false);
        }
        if let Some(bound) = self.bound(target) {
            let bound_target = bound.target.clone();
            return self.instance_of(value, &bound_target);
        }
        let constructor = target
            .to_ref::<JsObject>()
            .expect("a function is an object");
        let Some(mut object) = value.to_ref::<JsObject>() else {
            return Ok(false);
        };
        let prototype = self.get(&constructor, Atom::PROTOTYPE, target)?;
        if !prototype.is::<JsObject>() {
            return Err(self.type_error(
                "the 'prototype' of the right-hand side of 'instanceof' is not an object",
            ));
        }
        loop {
            self.charge(1)?;
            let proto = self.get_prototype_of(&object)?;
            if proto.bits() == prototype.bits() {
                return Ok(true);
            }
            let Some(next) = proto.to_ref() else {
                return Ok(false);
            };
            object = next;
        }
    }
}
