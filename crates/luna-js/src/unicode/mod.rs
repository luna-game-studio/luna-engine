//! Unicode data and the algorithms over it, modeled on QuickJS's `libunicode`: sets of code
//! points for general categories, scripts, script extensions and binary properties, the
//! classes of white space and identifiers, case conversion and normalization.
//!
//! The tables are generated from the Unicode Character Database by `examples/unicode_gen.rs`.

#![forbid(unsafe_code)]

mod case;
mod normalize;
#[rustfmt::skip]
mod tables;

pub use case::{
    canonicalize, to_lower_case, to_lower_case_within, to_upper_case, to_upper_case_within,
};
pub use normalize::{Form, combining_class, normalize, normalize_within};
pub use tables::UNICODE_VERSION;

/// The last code point.
const LAST: u32 = 0x10FFFF;

/// A set of code points: ranges with both ends inside, in order, none touching another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharSet(Vec<(u32, u32)>);

impl CharSet {
    /// The empty set.
    pub fn new() -> CharSet {
        CharSet::default()
    }

    /// The set of the code points in `ranges`, which may come in any order and overlap.
    pub fn from_ranges(ranges: impl IntoIterator<Item = (u32, u32)>) -> CharSet {
        let mut set = CharSet(ranges.into_iter().collect());
        set.tidy();
        set
    }

    /// The set's ranges.
    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.0
    }

    /// Whether the set has no code point.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `code` is in the set.
    pub fn contains(&self, code: u32) -> bool {
        let after = self.0.partition_point(|range| range.0 <= code);
        after > 0 && code <= self.0[after - 1].1
    }

    /// Adds the code points from `first` to `last`.
    pub fn add(&mut self, first: u32, last: u32) {
        match self.0.last_mut() {
            // What starts in the last range or right after it makes that range longer.
            Some(range) if range.0 <= first && first <= range.1 + 1 => range.1 = range.1.max(last),
            Some(range) if first <= range.1 => {
                self.0.push((first, last));
                self.tidy();
            }
            _ => self.0.push((first, last)),
        }
    }

    /// Adds every code point of `other`.
    pub fn union(&mut self, other: &CharSet) {
        self.0.extend(&other.0);
        self.tidy();
    }

    /// Keeps the code points that are in `other` too.
    pub fn intersect(&mut self, other: &CharSet) {
        let mut kept = Vec::new();
        let (mut mine, mut theirs) = (0, 0);
        while mine < self.0.len() && theirs < other.0.len() {
            let (a, b) = (self.0[mine], other.0[theirs]);
            if a.0.max(b.0) <= a.1.min(b.1) {
                kept.push((a.0.max(b.0), a.1.min(b.1)));
            }
            if a.1 < b.1 {
                mine += 1;
            } else {
                theirs += 1;
            }
        }
        self.0 = kept;
    }

    /// Removes the code points of `other`.
    pub fn subtract(&mut self, other: &CharSet) {
        let mut outside = other.clone();
        outside.invert();
        self.intersect(&outside);
    }

    /// Replaces the set by the code points that are not in it.
    pub fn invert(&mut self) {
        let mut outside = Vec::with_capacity(self.0.len() + 1);
        let mut next = 0;
        for &(first, last) in &self.0 {
            if first > next {
                outside.push((next, first - 1));
            }
            next = last + 1;
        }
        if next <= LAST {
            outside.push((next, LAST));
        }
        self.0 = outside;
    }

    /// Sorts the ranges and joins those that overlap or touch.
    fn tidy(&mut self) {
        self.0.sort_unstable();
        let mut kept: Vec<(u32, u32)> = Vec::with_capacity(self.0.len());
        for &(first, last) in &self.0 {
            match kept.last_mut() {
                Some(previous) if first <= previous.1 + 1 => previous.1 = previous.1.max(last),
                _ => kept.push((first, last)),
            }
        }
        self.0 = kept;
    }
}

/// Reads the tables' numbers: seven bits a byte, the lowest first, the top bit set on all
/// but a number's last byte.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, at: 0 }
    }

    fn done(&self) -> bool {
        self.at >= self.bytes.len()
    }

    fn byte(&mut self) -> u8 {
        self.at += 1;
        self.bytes[self.at - 1]
    }

    fn number(&mut self) -> u32 {
        let (mut value, mut shift) = (0, 0);
        loop {
            let byte = self.byte();
            value |= u32::from(byte & 0x7F) << shift;
            shift += 7;
            if byte < 0x80 {
                return value;
            }
        }
    }

    fn take(&mut self, count: usize) -> &'a [u8] {
        self.at += count;
        &self.bytes[self.at - count..self.at]
    }
}

/// The number recorded for `name` in a table of names in order.
fn named<T: Copy>(names: &[(&str, T)], name: &str) -> Option<T> {
    let found = names.binary_search_by(|entry| entry.0.cmp(name)).ok()?;
    Some(names[found].1)
}

/// The code points of the runs of a table of valued runs (each a length and one byte) whose
/// value `wanted` accepts.
fn runs_with(runs: &[u8], wanted: impl Fn(u8) -> bool) -> CharSet {
    let mut set = CharSet::new();
    let mut reader = Reader::new(runs);
    let mut next = 0;
    while !reader.done() {
        let length = reader.number();
        if wanted(reader.byte()) {
            set.add(next, next + length - 1);
        }
        next += length;
    }
    set
}

/// The code points whose general category is `name`: a category (`Lu`, `Uppercase_Letter`)
/// or a group of them (`L`, `Letter`), by any name the Unicode Character Database gives it.
pub fn general_category(name: &str) -> Option<CharSet> {
    let mask = named(&tables::CATEGORY_NAMES, name)?;
    Some(runs_with(&tables::CATEGORY_RUNS, |category| {
        mask >> category & 1 != 0
    }))
}

/// The code points whose script is `name` (`Latin`, `Latn`).
pub fn script(name: &str) -> Option<CharSet> {
    let number = named(&tables::SCRIPT_NAMES, name)?;
    Some(runs_with(&tables::SCRIPT_RUNS, |script| script == number))
}

/// The code points that have the script `name` among their script extensions: those listed
/// with it, and those of that script that are listed with no extensions of their own.
pub fn script_extensions(name: &str) -> Option<CharSet> {
    let number = named(&tables::SCRIPT_NAMES, name)?;
    let (mut with, mut listed) = (CharSet::new(), CharSet::new());
    let mut reader = Reader::new(&tables::SCRIPT_EXTENSION_RUNS);
    let mut next = 0;
    while !reader.done() {
        let length = reader.number();
        let count = usize::from(reader.byte());
        let scripts = reader.take(count);
        if count > 0 {
            listed.add(next, next + length - 1);
        }
        if scripts.contains(&number) {
            with.add(next, next + length - 1);
        }
        next += length;
    }
    let mut set = runs_with(&tables::SCRIPT_RUNS, |script| script == number);
    set.subtract(&listed);
    set.union(&with);
    Some(set)
}

/// The code points of the binary property `name` (`Alphabetic`, `Alpha`), for the properties
/// a regular expression can name.
pub fn binary_property(name: &str) -> Option<CharSet> {
    match name {
        "Any" => Some(CharSet(vec![(0, LAST)])),
        "ASCII" => Some(CharSet(vec![(0, 0x7F)])),
        "Assigned" => {
            let mut set = general_category("Cn")?;
            set.invert();
            Some(set)
        }
        _ => {
            let index = named(&tables::PROPERTY_NAMES, name)?;
            let mut set = CharSet::new();
            let mut reader = Reader::new(tables::PROPERTY_RUNS[usize::from(index)]);
            let mut next = 0;
            while !reader.done() {
                next += reader.number();
                let length = reader.number();
                set.add(next, next + length - 1);
                next += length;
            }
            Some(set)
        }
    }
}

/// The code points and the sequences of several code points of the property of strings
/// `name` (`RGI_Emoji`, `Basic_Emoji`), the sequences in no particular order.
pub fn property_of_strings(name: &str) -> Option<(CharSet, Vec<Vec<u32>>)> {
    let wanted = |property: &str| name == "RGI_Emoji" || name == property;
    let mut found = None;
    for &(property, runs, strings) in tables::STRING_PROPERTIES.iter() {
        if !wanted(property) {
            continue;
        }
        let (set, sequences) = found.get_or_insert_with(|| (CharSet::new(), Vec::new()));
        let mut reader = Reader::new(runs);
        let mut next = 0;
        while !reader.done() {
            next += reader.number();
            let length = reader.number();
            set.add(next, next + length - 1);
            next += length;
        }
        let codes = |sequence: &str| sequence.chars().map(u32::from).collect();
        sequences.extend(strings.split_whitespace().map(codes));
    }
    found
}

/// The code points a regular expression's `\p{name}` or `\p{name=value}` stands for: a
/// general category, a script or a script's extensions by value, or alone a general
/// category's value or a binary property. Names are exact. With the set comes how many
/// bytes of the tables of general categories and of scripts were read for it: what the work
/// grows with beyond the set's ranges.
pub fn property(name: &str, value: Option<&str>) -> Option<(CharSet, usize)> {
    let categories = tables::CATEGORY_RUNS.len();
    let scripts = tables::SCRIPT_RUNS.len();
    match (name, value) {
        ("General_Category" | "gc", Some(value)) => Some((general_category(value)?, categories)),
        ("Script" | "sc", Some(value)) => Some((script(value)?, scripts)),
        ("Script_Extensions" | "scx", Some(value)) => Some((
            script_extensions(value)?,
            scripts + tables::SCRIPT_EXTENSION_RUNS.len(),
        )),
        (_, Some(_)) => None,
        // Of the binary properties only `Assigned` is read from the general categories.
        (name, None) => match general_category(name) {
            Some(set) => Some((set, categories)),
            None if name == "Assigned" => Some((binary_property(name)?, categories)),
            None => Some((binary_property(name)?, 0)),
        },
    }
}

/// Whether `code` has the binary property at `index` of the tables.
// shortcut: reads the property's runs from U+0000, at most a few thousand bytes; when a
// profile shows these lookups, give the tables an index of positions as QuickJS's have.
fn has_property(index: usize, code: u32) -> bool {
    let mut reader = Reader::new(tables::PROPERTY_RUNS[index]);
    let mut next = 0;
    while !reader.done() {
        next += reader.number();
        if code < next {
            return false;
        }
        next += reader.number();
        if code < next {
            return true;
        }
    }
    false
}

/// ECMAScript's WhiteSpace and LineTerminator: ranges in order, both ends inside.
pub const WHITE_SPACE: [(u32, u32); 10] = [
    (0x09, 0x0D),
    (0x20, 0x20),
    (0xA0, 0xA0),
    (0x1680, 0x1680),
    (0x2000, 0x200A),
    (0x2028, 0x2029),
    (0x202F, 0x202F),
    (0x205F, 0x205F),
    (0x3000, 0x3000),
    (0xFEFF, 0xFEFF),
];

/// Whether `code` is ECMAScript's WhiteSpace or LineTerminator: what `trim` removes and `\s`
/// matches.
pub fn is_white_space(code: u32) -> bool {
    let inside = |range: &(u32, u32)| range.0 <= code && code <= range.1;
    WHITE_SPACE.iter().any(inside)
}

/// `units` without the white space at its start, at its end, or both.
pub fn trim(units: &[u16], start: bool, end: bool) -> &[u16] {
    let space = |unit: &u16| is_white_space(u32::from(*unit));
    let first = if start {
        units.iter().position(|unit| !space(unit))
    } else {
        Some(0)
    };
    let Some(first) = first else { return &[] };
    let last = if end {
        units.iter().rposition(|unit| !space(unit))
    } else {
        units.len().checked_sub(1)
    };
    last.map_or(&[], |last| &units[first..=last])
}

/// Whether `code` has the property `ID_Start`.
pub fn is_id_start(code: u32) -> bool {
    match u8::try_from(code) {
        Ok(byte) if byte < 0x80 => byte.is_ascii_alphabetic(),
        _ => has_property(tables::ID_START, code),
    }
}

/// Whether `code` has the property `ID_Continue`.
pub fn is_id_continue(code: u32) -> bool {
    match u8::try_from(code) {
        Ok(byte) if byte < 0x80 => byte.is_ascii_alphanumeric() || byte == b'_',
        _ => has_property(tables::ID_CONTINUE, code),
    }
}

/// Whether `units` has no surrogate without its other half.
pub fn is_well_formed(units: &[u16]) -> bool {
    char::decode_utf16(units.iter().copied()).all(|unit| unit.is_ok())
}

/// `units` with U+FFFD in place of each surrogate without its other half.
pub fn to_well_formed(units: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(units.len());
    for unit in char::decode_utf16(units.iter().copied()) {
        let unit = unit.unwrap_or(char::REPLACEMENT_CHARACTER);
        out.extend_from_slice(unit.encode_utf16(&mut [0; 2]));
    }
    out
}

/// The code points of `units`: a surrogate pair is one, and a surrogate without its other
/// half is itself.
fn code_points(units: &[u16]) -> impl Iterator<Item = u32> + '_ {
    char::decode_utf16(units.iter().copied()).map(|unit| match unit {
        Ok(character) => u32::from(character),
        Err(error) => u32::from(error.unpaired_surrogate()),
    })
}

/// Appends `code` to `out` as one or two code units.
/// Why a conversion within bounds made nothing: its result would be longer than it may be,
/// or what it makes would take more bytes than it may.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passed {
    Length,
    Room,
}

/// The code units a code point takes.
fn width(code: u32) -> usize {
    if code > 0xFFFF { 2 } else { 1 }
}

fn push_code_point(out: &mut Vec<u16>, code: u32) {
    match u16::try_from(code) {
        Ok(unit) => out.push(unit),
        Err(_) => {
            let code = code - 0x10000;
            out.push(0xD800 | (code >> 10) as u16);
            out.push(0xDC00 | (code & 0x3FF) as u16);
        }
    }
}
