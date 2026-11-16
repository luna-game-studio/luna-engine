//! Normalization: the four forms, with Hangul syllables decomposed and composed by
//! arithmetic.

use super::{Passed, code_points, push_code_point, tables, width};

/// A normalization form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// Canonical decomposition, then canonical composition.
    Nfc,
    /// Canonical decomposition.
    Nfd,
    /// Compatibility decomposition, then canonical composition.
    Nfkc,
    /// Compatibility decomposition.
    Nfkd,
}

impl Form {
    /// The form `name` names: `NFC`, `NFD`, `NFKC` or `NFKD`, in exactly that spelling.
    pub fn from_name(name: &str) -> Option<Form> {
        match name {
            "NFC" => Some(Form::Nfc),
            "NFD" => Some(Form::Nfd),
            "NFKC" => Some(Form::Nfkc),
            "NFKD" => Some(Form::Nfkd),
            _ => None,
        }
    }
}

// Hangul syllables are a leading consonant, a vowel and an optional trailing consonant.
const SYLLABLES: u32 = 0xAC00;
const LEADING: u32 = 0x1100;
const VOWELS: u32 = 0x1161;
const TRAILING: u32 = 0x11A7;
const VOWEL_COUNT: u32 = 21;
const TRAILING_COUNT: u32 = 28;
const SYLLABLE_COUNT: u32 = 19 * VOWEL_COUNT * TRAILING_COUNT;

/// `units` in the form `form`. A surrogate without its other half stays as it is.
pub fn normalize(units: &[u16], form: Form) -> Vec<u16> {
    normalize_within(units, form, usize::MAX, usize::MAX).expect("no bound")
}

/// `units` in the form `form`, as [`normalize`] makes it, unless the result would be longer
/// than `max_units` code units or the lists that make it would take more than `room` bytes:
/// the decomposed code points at four bytes each and the result at two a code unit. The
/// decomposition is counted before it is made, up to where it passes a bound.
pub fn normalize_within(
    units: &[u16],
    form: Form,
    max_units: usize,
    room: usize,
) -> Result<Vec<u16>, Passed> {
    let (compat, compose) = match form {
        Form::Nfc => (false, true),
        Form::Nfd => (false, false),
        Form::Nfkc => (true, true),
        Form::Nfkd => (true, false),
    };
    // Below these no character has a mapping of the form's kind or combines with another.
    let first_changed = match form {
        Form::Nfc => 0x300,
        Form::Nfd => 0xC0,
        Form::Nfkc | Form::Nfkd => 0xA0,
    };
    if units.iter().all(|unit| *unit < first_changed) {
        return match units.len() {
            length if length > max_units => Err(Passed::Length),
            length if length.saturating_mul(2) > room => Err(Passed::Room),
            _ => Ok(units.to_vec()),
        };
    }
    // The count stops once the decomposition passes either bound, so what it reads is
    // bounded by them too. A character composes from at most four code points.
    let mut count = 0usize;
    for code in code_points(units) {
        decompose(&mut |_| count += 1, code, compat);
        let fewest = if compose { count.div_ceil(4) } else { count };
        if fewest > max_units {
            return Err(Passed::Length);
        }
        if count.saturating_mul(4) > room {
            return Err(Passed::Room);
        }
    }
    let mut codes = Vec::with_capacity(count);
    for code in code_points(units) {
        decompose(&mut |code| codes.push(code), code, compat);
    }
    reorder(&mut codes);
    if compose {
        compose_in_place(&mut codes);
    }
    let length: usize = codes.iter().map(|code| width(*code)).sum();
    if length > max_units {
        return Err(Passed::Length);
    }
    if count * 4 + length * 2 > room {
        return Err(Passed::Room);
    }
    let mut out = Vec::with_capacity(length);
    codes
        .iter()
        .for_each(|code| push_code_point(&mut out, *code));
    Ok(out)
}

/// The mapping at `index` of the table of decompositions.
fn mapping(index: usize) -> impl Iterator<Item = u32> {
    let offsets = &tables::DECOMPOSITION_OFFSETS;
    let units =
        &tables::DECOMPOSITION_POOL[usize::from(offsets[index])..usize::from(offsets[index + 1])];
    code_points(units)
}

/// Appends the full decomposition of `code`.
fn decompose(out: &mut impl FnMut(u32), code: u32, compat: bool) {
    if (SYLLABLES..SYLLABLES + SYLLABLE_COUNT).contains(&code) {
        let syllable = code - SYLLABLES;
        out(LEADING + syllable / (VOWEL_COUNT * TRAILING_COUNT));
        out(VOWELS + syllable % (VOWEL_COUNT * TRAILING_COUNT) / TRAILING_COUNT);
        if !syllable.is_multiple_of(TRAILING_COUNT) {
            out(TRAILING + syllable % TRAILING_COUNT);
        }
        return;
    }
    let codes = &tables::DECOMPOSITION_CODES;
    match codes.binary_search_by_key(&code, |entry| entry & 0x1F_FFFF) {
        Ok(index) if compat || codes[index] >> 31 == 0 => {
            mapping(index).for_each(|code| decompose(out, code, compat));
        }
        _ => out(code),
    }
}

/// The canonical combining class of `code`.
pub fn combining_class(code: u32) -> u8 {
    let runs = &tables::COMBINING_RUNS;
    let after = runs.partition_point(|run| run.0 <= code);
    match after.checked_sub(1).map(|index| runs[index]) {
        Some((start, length, class)) if code - start < u32::from(length) => class,
        _ => 0,
    }
}

/// Puts each run of characters with a combining class into the order of their classes,
/// keeping the order of those with the same class.
fn reorder(codes: &mut [u32]) {
    let mut start = 0;
    while start < codes.len() {
        let length = codes[start..]
            .iter()
            .take_while(|code| combining_class(**code) != 0)
            .count();
        codes[start..start + length].sort_by_key(|code| combining_class(*code));
        start += length + 1;
    }
}

/// The character `first` and `second` compose to.
fn compose_pair(first: u32, second: u32) -> Option<u32> {
    let leading = first.wrapping_sub(LEADING);
    let vowel = second.wrapping_sub(VOWELS);
    if leading < 19 && vowel < VOWEL_COUNT {
        return Some(SYLLABLES + (leading * VOWEL_COUNT + vowel) * TRAILING_COUNT);
    }
    let syllable = first.wrapping_sub(SYLLABLES);
    let trailing = second.wrapping_sub(TRAILING);
    if syllable < SYLLABLE_COUNT
        && syllable.is_multiple_of(TRAILING_COUNT)
        && (1..TRAILING_COUNT).contains(&trailing)
    {
        return Some(first + trailing);
    }
    let pair = |index: &u16| {
        let mut codes = mapping(usize::from(*index));
        (codes.next(), codes.next())
    };
    let wanted = (Some(first), Some(second));
    let found = tables::COMPOSITIONS
        .binary_search_by(|index| pair(index).cmp(&wanted))
        .ok()?;
    Some(tables::DECOMPOSITION_CODES[usize::from(tables::COMPOSITIONS[found])] & 0x1F_FFFF)
}

/// Composes each character with the nearest starter before it that it is not blocked from,
/// in a sequence that is decomposed and in canonical order.
fn compose_in_place(codes: &mut Vec<u32>) {
    let (mut kept, mut starter) = (0, None);
    for at in 0..codes.len() {
        let code = codes[at];
        let class = combining_class(code);
        // In canonical order only the character just before can block: one between the
        // starter and this character whose class is not lower.
        let free = starter
            .filter(|starter| starter + 1 == kept || combining_class(codes[kept - 1]) < class);
        if let Some(starter) = free
            && let Some(composed) = compose_pair(codes[starter], code)
        {
            codes[starter] = composed;
            continue;
        }
        if class == 0 {
            starter = Some(kept);
        }
        codes[kept] = code;
        kept += 1;
    }
    codes.truncate(kept);
}
