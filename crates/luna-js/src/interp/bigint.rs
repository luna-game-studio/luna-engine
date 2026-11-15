//! What the interpreter does with BigInts: ToNumeric, ToBigInt and StringToBigInt, the
//! operators on two BigInts, and their comparisons with Numbers and strings. Work that grows
//! with a BigInt's limbs is charged a unit of fuel per [`LIMB_OPS_PER_UNIT`] limb operations
//! before it is done.

use luna_js_num::Form;
use std::cmp::Ordering;

use crate::bigint::{self, BIGINT_SIZE, BigInt, Bitwise, Limbs, TooLarge};
use crate::bytecode::Op;
use crate::heap::{Ref, Value};
use crate::limits::{BYTES_PER_UNIT, LIMB_OPS_PER_UNIT, Terminated};
use crate::runtime::{Exception, Runtime};
use crate::string::{CodeUnits, JsString};

use super::Hint;

/// A numeric value: what ToNumeric gives.
pub(crate) enum Numeric {
    Number(f64),
    BigInt(Ref<BigInt>),
}

impl Runtime {
    /// Charges the fuel `ops` limb operations cost.
    pub(crate) fn charge_limb_ops(&mut self, ops: u64) -> Result<(), Exception> {
        self.charge(ops / LIMB_OPS_PER_UNIT)
    }

    /// A BigInt value of `limbs`, counted against the memory cap before it is made; a
    /// result past [`bigint::MAX_BITS`] is a `RangeError`.
    pub(crate) fn bigint(&mut self, limbs: Result<Limbs, TooLarge>) -> Result<Value, Exception> {
        let Ok(limbs) = limbs else {
            return Err(self.range_error("the BigInt would be larger than 2^20 bits"));
        };
        if limbs.len() > 1 && !self.fits(BIGINT_SIZE + 8 * limbs.len() as u64) {
            return Err(Exception::terminated(Terminated::Memory));
        }
        Ok(self.heap.alloc(BigInt::from_limbs(limbs)).into())
    }

    /// ToNumeric: a Number or a BigInt.
    pub(crate) fn to_numeric(&mut self, value: &Value) -> Result<Numeric, Exception> {
        if let Some(number) = value.as_number() {
            return Ok(Numeric::Number(number));
        }
        let primitive = self.to_primitive(value, Hint::Number)?;
        match BigInt::from_value(&primitive) {
            Some(big) => Ok(Numeric::BigInt(big)),
            None => self.to_number(&primitive).map(Numeric::Number),
        }
    }

    /// ECMA-262's ToBigInt.
    pub(crate) fn to_bigint(&mut self, value: &Value) -> Result<Ref<BigInt>, Exception> {
        let primitive = self.to_primitive(value, Hint::Number)?;
        if let Some(big) = BigInt::from_value(&primitive) {
            return Ok(big);
        }
        if let Some(boolean) = primitive.as_boolean() {
            let value = self.bigint(Ok(vec![u64::from(boolean)]))?;
            return Ok(BigInt::from_value(&value).expect("a BigInt"));
        }
        if let Some(string) = JsString::from_value(&primitive) {
            return match self.string_to_bigint(&string)? {
                Some(limbs) => {
                    let value = self.bigint(Ok(limbs))?;
                    Ok(BigInt::from_value(&value).expect("a BigInt"))
                }
                None => Err(self.syntax_error("the string is not a BigInt")),
            };
        }
        let what = self.show(&primitive);
        Err(self.type_error(&format!("cannot convert {what} to a BigInt")))
    }

    /// ECMA-262's StringToBigInt: `None` when the string is not an integer, a `RangeError`
    /// when it is one past [`bigint::MAX_BITS`].
    pub(crate) fn string_to_bigint(
        &mut self,
        string: &JsString,
    ) -> Result<Option<Limbs>, Exception> {
        match self.string_integer(string)? {
            Some(Err(TooLarge)) => {
                Err(self.range_error("the BigInt would be larger than 2^20 bits"))
            }
            read => Ok(read.map(|limbs| limbs.expect("within the bound"))),
        }
    }

    /// The integer `string` spells: `None` when it spells none. A text too long for the
    /// bound is refused before it is converted.
    fn string_integer(
        &mut self,
        string: &JsString,
    ) -> Result<Option<Result<Limbs, TooLarge>>, Exception> {
        self.charge(string.len() as u64 / BYTES_PER_UNIT)?;
        let read = match string.code_units() {
            CodeUnits::Latin1(units) => integer(units),
            CodeUnits::Utf16(units) => integer(units),
        };
        let Some((negative, radix, significant, digits)) = read else {
            return Ok(None);
        };
        let Some(digits) = digits else {
            return Ok(Some(Err(TooLarge)));
        };
        self.charge_limb_ops(bigint::from_digits_cost(radix, significant))?;
        Ok(Some(bigint::from_digits(radix, &digits).and_then(
            |limbs| match negative {
                true => bigint::neg(&limbs),
                false => Ok(limbs),
            },
        )))
    }

    /// NumberToBigInt: a `RangeError` for a Number that is not an integer.
    pub(crate) fn number_to_bigint(&mut self, x: f64) -> Result<Value, Exception> {
        if !luna_js_num::is_integer(x) {
            let shown = self.number_text(x, Form::Shortest)?;
            return Err(self.range_error(&format!("{shown} is not an integer")));
        }
        self.bigint(Ok(bigint::from_f64(x)))
    }

    /// The text of a BigInt in `radix`, charged per limb operation.
    pub(crate) fn bigint_to_string(
        &mut self,
        big: &BigInt,
        radix: u32,
    ) -> Result<JsString, Exception> {
        self.charge_limb_ops(bigint::to_string_cost(big.limb_count()))?;
        let text = bigint::to_string(&big.limbs(), radix);
        self.string_room(text.len(), true)?;
        Ok(self.string(&text))
    }

    /// The operator `op` on two BigInts.
    pub(crate) fn bigint_binary(
        &mut self,
        op: Op,
        a: &BigInt,
        b: &BigInt,
    ) -> Result<Value, Exception> {
        let (x, y) = (a.limbs(), b.limbs());
        let (la, lb) = (x.len() as u64, y.len() as u64);
        let cost = match op {
            Op::Mul => la * lb,
            Op::Div | Op::Mod => la.saturating_sub(lb).saturating_add(1) * lb,
            // The base's magnitude is copied and measured first.
            Op::Exp => la,
            Op::Shl | Op::Shr => 0,
            _ => la.max(lb),
        };
        self.charge_limb_ops(cost)?;
        let result = match op {
            Op::Add => bigint::add(&x, &y),
            Op::Sub => bigint::sub(&x, &y),
            Op::Mul => bigint::mul(&x, &y),
            Op::Div | Op::Mod => {
                let Some((quotient, remainder)) = bigint::divrem(&x, &y) else {
                    return Err(self.range_error("division by zero"));
                };
                Ok(if op == Op::Div { quotient } else { remainder })
            }
            Op::Exp => {
                if b.is_negative() {
                    return Err(self.range_error("the exponent is negative"));
                }
                let exponent = b.as_i64().map_or(u64::MAX, |e| e as u64);
                if !bigint::pow_fits(&x, exponent) {
                    return Err(self.range_error("the BigInt would be larger than 2^20 bits"));
                }
                self.charge_limb_ops(bigint::pow_cost(&x, exponent))?;
                bigint::pow(&x, exponent)
            }
            Op::Shl | Op::Shr => {
                // A shift past what any BigInt holds is clamped: it is 0, −1 or too large.
                let amount =
                    b.as_i64()
                        .unwrap_or(if b.is_negative() { i64::MIN } else { i64::MAX });
                let amount = if op == Op::Shr {
                    amount.saturating_neg()
                } else {
                    amount
                };
                let shifted = bigint::shift_left(&x, amount);
                // Charged once done: a shift's work is at most the bound's limbs.
                if let Ok(limbs) = &shifted {
                    self.charge_limb_ops(la + limbs.len() as u64)?;
                }
                shifted
            }
            Op::BitAnd => Ok(bigint::bitwise(Bitwise::And, &x, &y)),
            Op::BitOr => Ok(bigint::bitwise(Bitwise::Or, &x, &y)),
            Op::BitXor => Ok(bigint::bitwise(Bitwise::Xor, &x, &y)),
            Op::UShr => return Err(self.type_error("a BigInt has no unsigned right shift")),
            _ => unreachable!("{} is not an arithmetic operator", op.name()),
        };
        self.bigint(result)
    }

    /// The unary operator `op` on a BigInt: `-`, `~`, `++`, `--`, or ToNumeric itself.
    pub(crate) fn bigint_unary(&mut self, op: Op, big: Ref<BigInt>) -> Result<Value, Exception> {
        let limbs = big.limbs();
        self.charge_limb_ops(limbs.len() as u64)?;
        let result = match op {
            Op::Neg => bigint::neg(&limbs),
            Op::BitNot => Ok(bigint::not(&limbs)),
            Op::Inc => bigint::add(&limbs, &[1]),
            Op::Dec => bigint::sub(&limbs, &[1]),
            Op::ToNumeric => return Ok(big.into()),
            _ => return Err(self.type_error("cannot convert a BigInt to a number")),
        };
        self.bigint(result)
    }

    /// How a BigInt compares with a Number, a string or another BigInt that is not a
    /// Number; `None` when they do not compare (NaN, a string that is no integer).
    pub(crate) fn bigint_compare(
        &mut self,
        big: &BigInt,
        other: &Value,
    ) -> Result<Option<Ordering>, Exception> {
        let limbs = big.limbs();
        if let Some(x) = other.as_number() {
            return Ok(bigint::cmp_f64(&limbs, x));
        }
        if let Some(other) = BigInt::from_value(other) {
            self.charge_limb_ops(limbs.len() as u64)?;
            return Ok(Some(bigint::cmp(&limbs, &other.limbs())));
        }
        if let Some(string) = JsString::from_value(other) {
            // A text past the bound compares with nothing, as NaN does.
            return Ok(match self.string_integer(&string)? {
                Some(Ok(other)) => Some(bigint::cmp(&limbs, &other)),
                _ => None,
            });
        }
        unreachable!("a BigInt is compared with a primitive")
    }
}

/// Whether two BigInts are equal.
pub(crate) fn bigint_equal(a: &BigInt, b: &BigInt) -> bool {
    a.limbs() == b.limbs()
}

/// The sign, the radix and the count of significant digits of the integer `units` spell,
/// and its digits when they are few enough for the bound; `None` when it spells none. As
/// in official QuickJS, digits past the bound are refused before what follows them is
/// read.
fn integer<T: luna_js_num::Unit>(units: &[T]) -> Option<(bool, u32, usize, Option<Vec<u8>>)> {
    let text = luna_js_num::integer_text(units, false)?;
    let significant = text.significant();
    if bigint::too_many_digits(text.radix, significant) {
        return Some((text.negative, text.radix, significant, None));
    }
    let digits = text.whole.then(|| text.digits())?;
    Some((text.negative, text.radix, significant, Some(digits)))
}
