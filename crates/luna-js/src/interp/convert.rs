//! ECMA-262's abstract operations on values: the conversions, the comparisons, and reading
//! and writing a property of any value.

use crate::atom::{Atom, Key, Name, Symbol};
use crate::heap::Value;
use crate::object::{Class, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::{JsString, StringBuilder};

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
    } else {
        Type::Undefined
    }
}

/// The text of a number, as ECMA-262's Number::toString gives it in radix 10.
// shortcut: Rust's shortest digits that read back as the same double, laid out as ECMA-262
// asks; the port of QuickJS's dtoa replaces it together with the other radixes.
pub fn number_to_string(number: f64) -> String {
    if number.is_nan() {
        return "NaN".to_string();
    }
    if number == 0.0 {
        return "0".to_string();
    }
    if number.is_infinite() {
        return if number > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        }
        .to_string();
    }
    let sign = if number < 0.0 { "-" } else { "" };
    let scientific = format!("{:e}", number.abs());
    let (mantissa, exponent) = scientific.split_once('e').expect("an exponent");
    let digits: String = mantissa.chars().filter(|digit| *digit != '.').collect();
    // The digits are `0.digits` times ten to the power `point`.
    let point = exponent.parse::<i32>().expect("an integer") + 1;
    let count = digits.len() as i32;
    let body = if count <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - count) as usize))
    } else if 0 < point && point <= 21 {
        format!(
            "{}.{}",
            &digits[..point as usize],
            &digits[point as usize..]
        )
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat(-point as usize))
    } else {
        let sign = if point > 0 { "+" } else { "-" };
        let fraction = if count > 1 { "." } else { "" };
        format!(
            "{}{fraction}{}e{sign}{}",
            &digits[..1],
            &digits[1..],
            (point - 1).abs()
        )
    };
    format!("{sign}{body}")
}

/// Whether `unit` is white space or a line terminator to `trim` and to a number's text.
pub fn is_white_space(unit: u16) -> bool {
    matches!(
        unit,
        0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF
    )
}

/// The number a string converts to: ECMA-262's StringToNumber.
// shortcut: Rust's correctly rounded parse after the grammar is checked here, and a radix
// literal summed digit by digit, which rounds more than once above 2^53; string-to-number
// in `luna-js-num` replaces it.
pub fn string_to_number(string: &JsString) -> f64 {
    let units: Vec<u16> = string.units().collect();
    let start = units.iter().position(|unit| !is_white_space(*unit));
    let Some(start) = start else { return 0.0 };
    let end = units
        .iter()
        .rposition(|unit| !is_white_space(*unit))
        .map_or(0, |last| last + 1);
    let Ok(text) = String::from_utf16(&units[start..end]) else {
        return f64::NAN;
    };
    let radix = match text.get(..2) {
        Some("0x" | "0X") => 16,
        Some("0o" | "0O") => 8,
        Some("0b" | "0B") => 2,
        _ => 10,
    };
    if radix != 10 {
        let mut digits = text[2..].chars().map(|digit| digit.to_digit(radix));
        let sum = digits.try_fold(0.0, |sum, digit| {
            Some(sum * f64::from(radix) + f64::from(digit?))
        });
        return sum.filter(|_| text.len() > 2).unwrap_or(f64::NAN);
    }
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(&text);
    if unsigned == "Infinity" {
        return if text.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    // Digits with at most one point, then an optional exponent: what Rust parses too, but
    // for the names it also accepts.
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (unsigned, None),
    };
    let all_digits =
        |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mantissa_ok = (whole.is_empty() || all_digits(whole))
        && (fraction.is_empty() || all_digits(fraction))
        && !(whole.is_empty() && fraction.is_empty());
    let exponent_ok = exponent
        .is_none_or(|exponent| all_digits(exponent.strip_prefix(['+', '-']).unwrap_or(exponent)));
    if !mantissa_ok || !exponent_ok {
        return f64::NAN;
    }
    text.parse().unwrap_or(f64::NAN)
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

    /// What `value` reads as in a message.
    pub(crate) fn show(&self, value: &Value) -> String {
        if let Some(string) = JsString::from_value(value) {
            return format!("{string:?}");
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
        let methods = match hint {
            Hint::String => [Atom::TO_STRING, Atom::VALUE_OF],
            _ => [Atom::VALUE_OF, Atom::TO_STRING],
        };
        for method in methods {
            let method = self.get(&object, method, value)?;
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
            Type::String => Ok(string_to_number(
                &JsString::from_value(value).expect("a string"),
            )),
            Type::Symbol => Err(self.type_error("cannot convert a symbol to a number")),
            Type::Object | Type::Number => {
                let primitive = self.to_primitive(value, Hint::Number)?;
                self.to_number(&primitive)
            }
        }
    }

    /// ToString.
    pub fn to_string(&mut self, value: &Value) -> Result<JsString, Exception> {
        if let Some(string) = JsString::from_value(value) {
            return Ok(string);
        }
        if let Some(number) = value.as_number() {
            return Ok(self.string(&number_to_string(number)));
        }
        let fixed = match type_of(value) {
            Type::Undefined => Atom::UNDEFINED,
            Type::Null => Atom::NULL,
            Type::Boolean if value.as_boolean() == Some(true) => Atom::TRUE,
            Type::Boolean => Atom::FALSE,
            Type::Symbol => return Err(self.type_error("cannot convert a symbol to a string")),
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
    fn primitive_proto(&self, _: &Value) -> Object {
        // Every primitive's prototype is `%Object.prototype%` until its own exists.
        let proto = self.intrinsic(Intrinsic::ObjectPrototype);
        proto.to_ref().expect("the realm has its object prototype")
    }

    /// ToObject.
    pub fn to_object(&mut self, value: &Value) -> Result<Object, Exception> {
        if let Some(object) = value.to_ref::<JsObject>() {
            return Ok(object);
        }
        let class = match type_of(value) {
            Type::Boolean => Class::Boolean(value.clone()),
            Type::Number => Class::Number(value.clone()),
            Type::String => Class::String(value.clone()),
            Type::Symbol => Class::Symbol(value.clone()),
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
            Type::Object if self.is_callable(value) => Atom::FUNCTION,
            Type::Object => Atom::OBJECT,
        }
    }

    /// IsStrictlyEqual: `===`.
    pub fn strictly_equal(&self, a: &Value, b: &Value) -> bool {
        match (a.as_number(), b.as_number()) {
            (Some(x), Some(y)) => x == y,
            (None, None) => match (JsString::from_value(a), JsString::from_value(b)) {
                (Some(x), Some(y)) => x == y,
                _ => a.bits() == b.bits(),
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
            return Ok(Some(x < y));
        }
        let (x, y) = (self.to_number(&a)?, self.to_number(&b)?);
        Ok(x.partial_cmp(&y).map(|order| order.is_lt()))
    }

    /// The two strings one after the other.
    pub fn concat(&mut self, a: &JsString, b: &JsString) -> JsString {
        if a.is_empty() {
            return b.clone();
        }
        if b.is_empty() {
            return a.clone();
        }
        // shortcut: every concatenation copies both strings; ropes when a gate on string
        // building in loops asks.
        let mut builder = StringBuilder::new();
        builder.push_string(a);
        builder.push_string(b);
        builder.finish(&mut self.heap)
    }

    /// `a + b`.
    pub fn add(&mut self, a: &Value, b: &Value) -> Result<Value, Exception> {
        let (a, b) = (
            self.to_primitive(a, Hint::Default)?,
            self.to_primitive(b, Hint::Default)?,
        );
        if JsString::from_value(&a).is_some() || JsString::from_value(&b).is_some() {
            let (a, b) = (self.to_string(&a)?, self.to_string(&b)?);
            return Ok(self.concat(&a, &b).into());
        }
        Ok(Value::number(self.to_number(&a)? + self.to_number(&b)?))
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
        let Some(constructor) = target.to_ref::<JsObject>() else {
            return Err(self.type_error("the right-hand side of 'instanceof' is not an object"));
        };
        let method = self.get(&constructor, Atom::SYMBOL_HAS_INSTANCE, target)?;
        if !method.is_undefined() && !method.is_null() {
            let result = self.call(&method, target, std::slice::from_ref(value))?;
            return Ok(self.to_boolean(&result));
        }
        if !self.is_callable(target) {
            return Err(self.type_error("the right-hand side of 'instanceof' is not callable"));
        }
        // OrdinaryHasInstance.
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
