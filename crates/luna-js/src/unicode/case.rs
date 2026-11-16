//! Case conversion: the full mappings `toUpperCase` and `toLowerCase` use, and the
//! canonicalization a regular expression that ignores case compares characters by.

use super::{CharSet, Passed, has_property, push_code_point, tables, width};

/// GREEK CAPITAL LETTER SIGMA, whose lower case depends on where it stands in a word.
const SIGMA: u32 = 0x3A3;

/// The code point that starts at `at`, and where the next one starts.
fn code_point_at(units: &[u16], at: usize) -> (u32, usize) {
    let unit = u32::from(units[at]);
    match units.get(at + 1) {
        Some(&low) if (0xD800..0xDC00).contains(&unit) && (0xDC00..0xE000).contains(&low) => (
            0x10000 + ((unit - 0xD800) << 10) + (u32::from(low) - 0xDC00),
            at + 2,
        ),
        _ => (unit, at + 1),
    }
}

/// The code point that ends at `at`, and where it starts.
fn code_point_before(units: &[u16], at: usize) -> (u32, usize) {
    let unit = u32::from(units[at - 1]);
    if at >= 2 && (0xDC00..0xE000).contains(&unit) && (0xD800..0xDC00).contains(&units[at - 2]) {
        return (code_point_at(units, at - 2).0, at - 2);
    }
    (unit, at - 1)
}

/// What a table of runs maps `code` to: itself when no run holds it.
fn mapped(table: &[[u32; 2]], code: u32) -> u32 {
    let after = table.partition_point(|run| run[0] & 0x1F_FFFF <= code);
    let Some(&[run, delta]) = after.checked_sub(1).map(|index| &table[index]) else {
        return code;
    };
    let (start, count, step) = (run & 0x1F_FFFF, run >> 21 & 0x3FF, (run >> 31) + 1);
    let offset = code - start;
    if offset < count * step && offset.is_multiple_of(step) {
        code.wrapping_add(delta)
    } else {
        code
    }
}

/// The several code units `code` maps to, when a table of such mappings lists it.
fn special(table: &'static [[u16; 4]], code: u32) -> Option<&'static [u16]> {
    let unit = u16::try_from(code).ok()?;
    let found = table.binary_search_by_key(&unit, |row| row[0]).ok()?;
    let mapping = &table[found][1..];
    Some(
        &mapping[..mapping
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(mapping.len())],
    )
}

/// Where a conversion writes: a count of the code units, or the code units.
enum Sink {
    Count(usize),
    Fill(Vec<u16>),
}

impl Sink {
    fn units(&mut self, units: &[u16]) {
        match self {
            Sink::Count(count) => *count += units.len(),
            Sink::Fill(out) => out.extend_from_slice(units),
        }
    }

    fn code(&mut self, code: u32) {
        match self {
            Sink::Count(count) => *count += width(code),
            Sink::Fill(out) => push_code_point(out, code),
        }
    }
}

/// Converts `units` by `convert`, once to count the result and once to write it, unless it
/// would be longer than `max_units` or take more than `room` bytes.
fn within(
    units: &[u16],
    max_units: usize,
    room: usize,
    convert: fn(&[u16], &mut Sink),
) -> Result<Vec<u16>, Passed> {
    let mut count = Sink::Count(0);
    convert(units, &mut count);
    let Sink::Count(length) = count else {
        unreachable!("a count")
    };
    if length > max_units {
        return Err(Passed::Length);
    }
    if length.saturating_mul(2) > room {
        return Err(Passed::Room);
    }
    let mut fill = Sink::Fill(Vec::with_capacity(length));
    convert(units, &mut fill);
    match fill {
        Sink::Fill(out) => Ok(out),
        Sink::Count(_) => unreachable!("the code units"),
    }
}

/// `units` in upper case by Unicode's default conversion: the simple mappings, and the
/// mappings to several characters that hold in every language and context.
pub fn to_upper_case(units: &[u16]) -> Vec<u16> {
    to_upper_case_within(units, usize::MAX, usize::MAX).expect("no bound")
}

/// `units` in upper case as [`to_upper_case`] converts them, unless the result would be
/// longer than `max_units` code units or take more than `room` bytes.
pub fn to_upper_case_within(
    units: &[u16],
    max_units: usize,
    room: usize,
) -> Result<Vec<u16>, Passed> {
    within(units, max_units, room, upper)
}

fn upper(units: &[u16], out: &mut Sink) {
    for code in super::code_points(units) {
        match special(&tables::UPPER_SPECIAL, code) {
            Some(several) => out.units(several),
            None => out.code(mapped(&tables::UPPER, code)),
        }
    }
}

/// `units` in lower case by Unicode's default conversion. A capital sigma becomes the final
/// form at the end of a word and the other form elsewhere.
pub fn to_lower_case(units: &[u16]) -> Vec<u16> {
    to_lower_case_within(units, usize::MAX, usize::MAX).expect("no bound")
}

/// `units` in lower case as [`to_lower_case`] converts them, unless the result would be
/// longer than `max_units` code units or take more than `room` bytes.
pub fn to_lower_case_within(
    units: &[u16],
    max_units: usize,
    room: usize,
) -> Result<Vec<u16>, Passed> {
    within(units, max_units, room, lower)
}

fn lower(units: &[u16], out: &mut Sink) {
    let mut at = 0;
    while at < units.len() {
        let (code, next) = code_point_at(units, at);
        if code == SIGMA {
            // Both forms are one code unit: a count need not tell them apart.
            let final_form = matches!(out, Sink::Fill(_)) && final_sigma(units, at, next);
            out.code(if final_form { 0x3C2 } else { 0x3C3 });
        } else if let Some(several) = special(&tables::LOWER_SPECIAL, code) {
            out.units(several);
        } else {
            out.code(mapped(&tables::LOWER, code));
        }
        at = next;
    }
}

/// Whether the sigma from `start` to `end` ends a word: a cased letter comes before it, with
/// only case-ignorable characters between, and none comes after it in the same way.
fn final_sigma(units: &[u16], start: usize, end: usize) -> bool {
    let ignorable = |code| has_property(tables::CASE_IGNORABLE, code);
    let cased = |code| has_property(tables::CASED, code);
    let mut at = start;
    let preceded = loop {
        if at == 0 {
            break false;
        }
        let (code, before) = code_point_before(units, at);
        at = before;
        // A character that is both, like the iota subscript, is passed over.
        if !ignorable(code) {
            break cased(code);
        }
    };
    let mut at = end;
    while preceded && at < units.len() {
        let (code, next) = code_point_at(units, at);
        at = next;
        if !ignorable(code) {
            return !cased(code);
        }
    }
    preceded
}

/// The character a regular expression that ignores case compares in place of `code`. In
/// Unicode mode that is simple case folding. Otherwise it is the upper case, unless that is
/// several characters or turns a character outside ASCII into one inside.
pub fn canonicalize(code: u32, unicode: bool) -> u32 {
    if unicode {
        return mapped(&tables::FOLD, code);
    }
    if special(&tables::UPPER_SPECIAL, code).is_some() {
        return code;
    }
    let upper = mapped(&tables::UPPER, code);
    if code >= 0x80 && upper < 0x80 {
        code
    } else {
        upper
    }
}

impl CharSet {
    /// Replaces each code point of the set by what `canonicalize` gives for it, and gives
    /// how many it replaced. The work grows with the set's ranges and that number, not with
    /// the tables.
    pub fn canonicalize(&mut self, unicode: bool) -> usize {
        let table = if unicode {
            &tables::FOLD[..]
        } else {
            &tables::UPPER[..]
        };
        let (mut changed, mut images) = (Vec::new(), Vec::new());
        for &(first, last) in self.ranges() {
            // The runs from the last one that starts at or before the range.
            let before = table.partition_point(|run| run[0] & 0x1F_FFFF <= first);
            for &[run, _] in &table[before.saturating_sub(1)..] {
                let (start, count, step) = (run & 0x1F_FFFF, run >> 21 & 0x3FF, (run >> 31) + 1);
                if start > last {
                    break;
                }
                // The run's code points that are in the range.
                let skipped = first.saturating_sub(start).div_ceil(step);
                for index in skipped..count.min((last - start) / step + 1) {
                    let code = start + index * step;
                    let image = canonicalize(code, unicode);
                    if image != code {
                        changed.push((code, code));
                        images.push((image, image));
                    }
                }
            }
        }
        let replaced = changed.len();
        self.subtract(&CharSet::from_ranges(changed));
        self.union(&CharSet::from_ranges(images));
        replaced
    }
}
