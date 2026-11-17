//! Strings: immutable arrays of UTF-16 code units, stored a byte each (Latin-1) when every
//! unit fits one and two bytes each otherwise, so that any unit is read by its index.

#![forbid(unsafe_code)]

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

use crate::bigint::BigInt;
use crate::heap::{Accounted, Copier, Heap, Kind, Nothing, Ref, Trace, Tracer, Value};
use crate::limits::{BYTES_PER_UNIT, LIMB_OPS_PER_UNIT};

/// A string's code units. A string that fits `Latin1` is never `Utf16`: equal strings have
/// equal storage.
#[derive(Clone, PartialEq, Eq)]
enum Units {
    Latin1(Box<[u8]>),
    Utf16(Box<[u16]>),
}

/// A string's code units as they are stored: a byte each, or two.
#[derive(Clone, Copy)]
pub enum CodeUnits<'a> {
    Latin1(&'a [u8]),
    Utf16(&'a [u16]),
}

/// QuickJS's hash of a string's code units.
fn hash_units(units: &Units) -> u32 {
    let fold = |hash: u32, unit: u32| hash.wrapping_mul(263).wrapping_add(unit);
    match units {
        Units::Latin1(units) => units.iter().fold(0, |h, u| fold(h, u32::from(*u))),
        Units::Utf16(units) => units.iter().fold(0, |h, u| fold(h, u32::from(*u))),
    }
}

/// The payload of a string's cell.
struct StringData {
    units: Units,
    /// Computed when first asked for.
    hash: OnceCell<u32>,
}

/// The accounted size of a string without its units.
pub(crate) const STRING_SIZE: u64 = 64;

impl Accounted for StringData {
    // shortcut: the units are a second allocation, which this size counts as the box that
    // points to it; when a gate on string speed or size asks, store them in the cell.
    const SIZE: u64 = STRING_SIZE;

    fn extra(&self) -> u64 {
        match &self.units {
            Units::Latin1(units) => units.len() as u64,
            Units::Utf16(units) => 2 * units.len() as u64,
        }
    }
}

impl Trace for StringData {
    type Holds = Nothing;
    const KIND: Kind = Kind::String;

    fn trace(&self, _: &mut Tracer<'_>) {}

    const COPIES: bool = true;

    const SHARES: bool = true;

    fn share(&self) {
        self.hash.get_or_init(|| hash_units(&self.units));
    }

    fn copy(&self, _: &mut Copier<'_>) -> StringData {
        let hash = OnceCell::new();
        if let Some(known) = self.hash.get() {
            let _ = hash.set(*known);
        }
        StringData {
            units: self.units.clone(),
            hash,
        }
    }
}

/// A string. Cloning it takes another reference to the same cell.
#[derive(Clone)]
pub struct JsString(Ref<StringData>);

impl JsString {
    /// The string's copy for the heap `copier` copies into.
    pub fn copy(&self, copier: &mut Copier<'_>) -> JsString {
        JsString(copier.cell(&self.0))
    }

    /// The string of `text`'s characters, each one or two UTF-16 code units.
    pub fn from_str(heap: &mut Heap, text: &str) -> JsString {
        let mut builder = StringBuilder::new();
        builder.push_str(text);
        builder.finish(heap)
    }

    /// The string of `units`, which need not be well-formed UTF-16: a surrogate without its
    /// other half stays as it is.
    pub fn from_utf16(heap: &mut Heap, units: &[u16]) -> JsString {
        let mut builder = StringBuilder::new();
        units.iter().for_each(|unit| builder.push(*unit));
        builder.finish(heap)
    }

    /// The string of `units`, each one a Latin-1 character.
    pub fn from_latin1(heap: &mut Heap, units: &[u8]) -> JsString {
        let (units, hash) = (Units::Latin1(units.into()), OnceCell::new());
        JsString(heap.alloc(StringData { units, hash }))
    }

    /// The string of `units`, kept where they are: each one a Latin-1 character.
    pub(crate) fn from_latin1_vec(heap: &mut Heap, units: Vec<u8>) -> JsString {
        let (units, hash) = (Units::Latin1(units.into()), OnceCell::new());
        JsString(heap.alloc(StringData { units, hash }))
    }

    /// The string of `units`, kept where they are, of which one at least is above 255.
    pub(crate) fn from_wide_vec(heap: &mut Heap, units: Vec<u16>) -> JsString {
        debug_assert!(units.iter().any(|unit| *unit > 255), "a unit above 255");
        let (units, hash) = (Units::Utf16(units.into()), OnceCell::new());
        JsString(heap.alloc(StringData { units, hash }))
    }

    /// The code units from `start` to `end`, not included.
    pub fn slice(&self, heap: &mut Heap, start: usize, end: usize) -> JsString {
        match &self.0.units {
            Units::Latin1(units) => JsString::from_latin1(heap, &units[start..end]),
            Units::Utf16(units) => JsString::from_utf16(heap, &units[start..end]),
        }
    }

    /// The code units where they are stored.
    pub fn code_units(&self) -> CodeUnits<'_> {
        match &self.0.units {
            Units::Latin1(units) => CodeUnits::Latin1(units),
            Units::Utf16(units) => CodeUnits::Utf16(units),
        }
    }

    /// The string `value` refers to, when it refers to one.
    pub fn from_value(value: &Value) -> Option<JsString> {
        value.to_ref().map(JsString)
    }

    /// The length in code units.
    pub fn len(&self) -> usize {
        match &self.0.units {
            Units::Latin1(units) => units.len(),
            Units::Utf16(units) => units.len(),
        }
    }

    /// Whether the string has no code unit.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether the string is stored a byte per code unit: every unit is 255 or less.
    pub fn is_latin1(&self) -> bool {
        matches!(self.0.units, Units::Latin1(_))
    }

    /// The code units, when the string is stored a byte per code unit.
    pub fn as_latin1(&self) -> Option<&[u8]> {
        match &self.0.units {
            Units::Latin1(units) => Some(units),
            Units::Utf16(_) => None,
        }
    }

    /// The code units, when the string is stored two bytes per code unit.
    pub fn as_utf16(&self) -> Option<&[u16]> {
        match &self.0.units {
            Units::Latin1(_) => None,
            Units::Utf16(units) => Some(units),
        }
    }

    /// The code unit at `index`.
    pub fn unit(&self, index: usize) -> Option<u16> {
        match &self.0.units {
            Units::Latin1(units) => units.get(index).copied().map(u16::from),
            Units::Utf16(units) => units.get(index).copied(),
        }
    }

    /// The code units in order.
    pub fn units(&self) -> impl Iterator<Item = u16> + '_ {
        (0..self.len()).map_while(|index| self.unit(index))
    }

    /// How many references the string's cell has, this one included.
    pub(crate) fn references(&self) -> u32 {
        self.0.count()
    }

    /// A hash of the code units: equal strings have equal hashes. QuickJS's function.
    pub fn hash(&self) -> u32 {
        *self.0.hash.get_or_init(|| hash_units(&self.0.units))
    }
}

impl From<JsString> for Value {
    fn from(string: JsString) -> Value {
        string.0.into()
    }
}

impl PartialEq for JsString {
    fn eq(&self, other: &JsString) -> bool {
        Ref::ptr_eq(&self.0, &other.0) || self.0.units == other.0.units
    }
}

/// The units of fuel comparing `a` and `b` costs when both are strings, or both BigInts: a
/// unit for each 64 code units the comparison may read, or each [`LIMB_OPS_PER_UNIT`]
/// limbs; none when they are the same value or, for equality, of different lengths.
pub(crate) fn comparison_units(a: &Value, b: &Value, ordering: bool) -> u64 {
    if let (Some(a), Some(b)) = (JsString::from_value(a), JsString::from_value(b)) {
        return a.comparison_units(&b, ordering);
    }
    match (BigInt::from_value(a), BigInt::from_value(b)) {
        (Some(x), Some(y)) if !Ref::ptr_eq(&x, &y) => {
            let (x, y) = (x.limb_count(), y.limb_count());
            match ordering || x == y {
                true => x.min(y) as u64 / LIMB_OPS_PER_UNIT,
                false => 0,
            }
        }
        _ => 0,
    }
}

impl JsString {
    /// The units of fuel comparing this string with `other` costs; see [`comparison_units`].
    pub(crate) fn comparison_units(&self, other: &JsString, ordering: bool) -> u64 {
        if Ref::ptr_eq(&self.0, &other.0) || (!ordering && self.len() != other.len()) {
            return 0;
        }
        self.len().min(other.len()) as u64 / BYTES_PER_UNIT
    }
}

impl Eq for JsString {}

impl Ord for JsString {
    /// By code units, as JavaScript's `<` compares strings: a string comes after its
    /// prefixes, and a character outside the basic plane before U+E000 to U+FFFF.
    fn cmp(&self, other: &JsString) -> Ordering {
        match (&self.0.units, &other.0.units) {
            (Units::Latin1(a), Units::Latin1(b)) => a.cmp(b),
            (Units::Utf16(a), Units::Utf16(b)) => a.cmp(b),
            _ => self.units().cmp(other.units()),
        }
    }
}

impl PartialOrd for JsString {
    fn partial_cmp(&self, other: &JsString) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Hash for JsString {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u32(JsString::hash(self));
    }
}

impl fmt::Debug for JsString {
    /// The text, with U+FFFD for a surrogate without its other half.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let units: Vec<u16> = self.units().collect();
        write!(f, "{:?}", String::from_utf16_lossy(&units))
    }
}

/// Builds a string a code unit at a time: a byte per unit until a unit above 255 arrives,
/// two bytes per unit from then on.
#[derive(Default)]
pub struct StringBuilder {
    /// The units while they all fit a byte; empty once `wide` is in use.
    narrow: Vec<u8>,
    wide: Option<Vec<u16>>,
}

impl StringBuilder {
    /// A builder with no code unit.
    pub fn new() -> StringBuilder {
        StringBuilder::default()
    }

    /// Appends a code unit.
    pub fn push(&mut self, unit: u16) {
        match (&mut self.wide, u8::try_from(unit)) {
            (Some(wide), _) => wide.push(unit),
            (None, Ok(byte)) => self.narrow.push(byte),
            (None, Err(_)) => {
                let narrow = std::mem::take(&mut self.narrow);
                let mut wide: Vec<u16> = narrow.into_iter().map(u16::from).collect();
                wide.push(unit);
                self.wide = Some(wide);
            }
        }
    }

    /// Appends the UTF-16 code units of `text`.
    pub fn push_str(&mut self, text: &str) {
        text.encode_utf16().for_each(|unit| self.push(unit));
    }

    /// Appends the code units of `string`.
    pub fn push_string(&mut self, string: &JsString) {
        string.units().for_each(|unit| self.push(unit));
    }

    /// How many code units were appended.
    pub fn len(&self) -> usize {
        self.wide.as_ref().map_or(self.narrow.len(), Vec::len)
    }

    /// Whether no code unit was appended.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether every code unit so far fits a byte.
    pub fn is_latin1(&self) -> bool {
        self.wide.is_none()
    }

    /// The string of the appended code units.
    pub fn finish(self, heap: &mut Heap) -> JsString {
        let units = match self.wide {
            Some(wide) => Units::Utf16(wide.into()),
            None => Units::Latin1(self.narrow.into()),
        };
        let hash = OnceCell::new();
        JsString(heap.alloc(StringData { units, hash }))
    }
}
