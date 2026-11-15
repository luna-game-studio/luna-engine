//! What `Date.parse` reads: ECMA-262's date-time string format first, then the other forms
//! official QuickJS reads (what `toString` and `toUTCString` write, RFC 2822's, and month
//! names, numbers, times and time zone names in most orders). A port of QuickJS's parser:
//! like it, it reads the first 127 code units, a unit past 255 as `x` but U+2212 as `-`.

/// The fields of a parsed date.
pub(super) struct Parsed {
    /// Year, month from 0, date, hours, minutes, seconds, milliseconds.
    pub fields: [i32; 7],
    /// The offset from UTC the text names, in minutes.
    pub offset: i32,
    /// Whether the fields are local time: the text names no offset.
    pub local: bool,
}

/// The text as QuickJS reads it, a byte per code unit and a zero byte at the end.
struct Text(Vec<u8>);

impl Text {
    fn at(&self, p: usize) -> u8 {
        self.0.get(p).copied().unwrap_or(0)
    }

    fn skip_char(&self, p: &mut usize, c: u8) -> bool {
        let found = self.at(*p) == c;
        *p += usize::from(found);
        found
    }

    fn skip_spaces(&self, p: &mut usize) -> u8 {
        while self.at(*p) == b' ' {
            *p += 1;
        }
        self.at(*p)
    }

    fn skip_separators(&self, p: &mut usize) {
        while matches!(self.at(*p), b'-' | b'/' | b'.' | b',') {
            *p += 1;
        }
    }

    /// Skips to the next byte of `stops` or the end.
    fn skip_until(&self, p: &mut usize, stops: &[u8]) {
        while self.at(*p) != 0 && !stops.contains(&self.at(*p)) {
            *p += 1;
        }
    }

    /// A number of `min` digits or more, and `max` at most when it is not 0.
    fn digits(&self, p: &mut usize, min: usize, max: usize) -> Option<i32> {
        let (start, mut at, mut value) = (*p, *p, 0i32);
        while self.at(at).is_ascii_digit() {
            if value >= 100_000_000 {
                return None;
            }
            value = value * 10 + i32::from(self.at(at) - b'0');
            at += 1;
            if at - start == max {
                break;
            }
        }
        if at - start < min {
            return None;
        }
        *p = at;
        Some(value)
    }

    /// An optional fraction of a second, `.` or `,` and up to nine digits, as whole
    /// milliseconds.
    fn milliseconds(&self, p: &mut usize, ms: &mut i32) {
        if !matches!(self.at(*p), b'.' | b',') {
            return;
        }
        let (start, mut at, mut scale, mut value) = (*p + 1, *p + 1, 100, 0);
        while self.at(at).is_ascii_digit() {
            value += i32::from(self.at(at) - b'0') * scale;
            scale /= 10;
            at += 1;
            if at - start == 9 {
                break;
            }
        }
        if at > start {
            *ms = value;
            *p = at;
        }
    }

    /// `Z` or an offset: `+HH:mm`, `+HHmm`, and when not `strict` also `+H` and longer runs
    /// of digits.
    fn offset(&self, p: &mut usize, strict: bool) -> Option<i32> {
        let mut at = *p;
        let sign = self.at(at);
        at += 1;
        let offset = match sign {
            b'+' | b'-' => {
                let start = at;
                let mut hours = self.digits(&mut at, 1, 0)?;
                let mut count = at - start;
                if strict && count != 2 && count != 4 {
                    return None;
                }
                while count > 4 {
                    count -= 2;
                    hours /= 100;
                }
                let minutes = if count > 2 {
                    let minutes = hours % 100;
                    hours /= 100;
                    minutes
                } else if self.skip_char(&mut at, b':') {
                    self.digits(&mut at, 2, 2)?
                } else if strict {
                    return None;
                } else {
                    0
                };
                if hours > 23 || minutes > 59 {
                    return None;
                }
                let offset = hours * 60 + minutes;
                if sign == b'+' { offset } else { -offset }
            }
            b'Z' => 0,
            _ => return None,
        };
        *p = at;
        Some(offset)
    }

    /// Whether `word` comes next, in any case; past it when it does.
    fn matches(&self, p: &mut usize, word: &[u8]) -> bool {
        let same = word
            .iter()
            .enumerate()
            .all(|(i, c)| self.at(*p + i).eq_ignore_ascii_case(c));
        if same {
            *p += word.len();
        }
        same
    }

    /// A month's name, by its first three letters: its number from 1.
    fn month(&self, p: &mut usize) -> Option<i32> {
        let found = (0..12).find(|month| {
            (0..3).all(|i| self.at(*p + i).eq_ignore_ascii_case(&MONTHS[month * 3 + i]))
        })?;
        *p += 3;
        Some(found as i32 + 1)
    }
}

const MONTHS: &[u8; 36] = b"JanFebMarAprMayJunJulAugSepOctNovDec";

/// The time zone names QuickJS knows, with their offsets in minutes.
const ZONES: [(&str, i32); 18] = [
    ("GMT", 0),
    ("UTC", 0),
    ("UT", 0),
    ("Z", 0),
    ("EDT", -4 * 60),
    ("EST", -5 * 60),
    ("CDT", -5 * 60),
    ("CST", -6 * 60),
    ("MDT", -6 * 60),
    ("MST", -7 * 60),
    ("PDT", -7 * 60),
    ("PST", -8 * 60),
    ("WET", 0),
    ("WEST", 60),
    ("CET", 60),
    ("CEST", 2 * 60),
    ("EET", 2 * 60),
    ("EEST", 3 * 60),
];

/// The date `units` writes, if it writes one QuickJS reads; its fields within their
/// ranges, `24:00` the only hour 24.
pub(super) fn parse(units: impl Iterator<Item = u16>) -> Option<Parsed> {
    let bytes = units.take(127).map(|unit| match unit {
        0x2212 => b'-',
        unit => u8::try_from(unit).unwrap_or(b'x'),
    });
    let text = Text(bytes.collect());
    let parsed = iso(&text).or_else(|| other(&text))?;
    let maxima = [0, 11, 31, 24, 59, 59];
    let fields = &parsed.fields;
    if (1..6).any(|i| fields[i] > maxima[i]) {
        return None;
    }
    if fields[3] == 24 && (fields[4] | fields[5] | fields[6]) != 0 {
        return None;
    }
    Some(parsed)
}

/// ECMA-262's date-time string format: a date-only form is UTC, a date-time form without
/// an offset local time.
fn iso(text: &Text) -> Option<Parsed> {
    let mut fields = [1970, 0, 1, 0, 0, 0, 0];
    let (mut p, mut local, mut offset) = (0, false, 0);
    let sign = text.at(p);
    if sign == b'-' || sign == b'+' {
        p += 1;
        let year = text.digits(&mut p, 6, 6)?;
        if sign == b'-' && year == 0 {
            return None;
        }
        fields[0] = if sign == b'-' { -year } else { year };
    } else {
        fields[0] = text.digits(&mut p, 4, 4)?;
    }
    if text.skip_char(&mut p, b'-') {
        fields[1] = text
            .digits(&mut p, 2, 2)?
            .checked_sub(1)
            .filter(|month| *month >= 0)?;
        if text.skip_char(&mut p, b'-') {
            fields[2] = text.digits(&mut p, 2, 2).filter(|date| *date >= 1)?;
        }
    }
    if text.skip_char(&mut p, b'T') {
        local = true;
        let time = text.digits(&mut p, 2, 2).and_then(|hours| {
            let colon = text.skip_char(&mut p, b':');
            Some((hours, text.digits(&mut p, 2, 2).filter(|_| colon)?))
        });
        let Some((hours, minutes)) = time else {
            // A `T` without a time: the text is this format's, and wrong.
            fields[3] = 100;
            return Some(Parsed {
                fields,
                offset,
                local,
            });
        };
        (fields[3], fields[4]) = (hours, minutes);
        if text.skip_char(&mut p, b':') {
            fields[5] = text.digits(&mut p, 2, 2)?;
            text.milliseconds(&mut p, &mut fields[6]);
        }
    }
    if text.at(p) != 0 {
        local = false;
        offset = text.offset(&mut p, true)?;
    }
    (text.at(p) == 0).then_some(Parsed {
        fields,
        offset,
        local,
    })
}

/// The year a two-digit number names: 50 to 99 the 1900s, 0 to 49 the 2000s.
fn full_year(value: i32) -> i32 {
    value + i32::from(value < 100) * 1900 + i32::from(value < 50) * 100
}

/// What `toString` and `toUTCString` write, and the other forms QuickJS reads.
fn other(text: &Text) -> Option<Parsed> {
    let mut fields = [2001, 1, 1, 0, 0, 0, 0];
    let (mut p, mut local, mut offset) = (0, true, 0);
    let (mut has_year, mut has_month, mut has_time) = (false, false, false);
    let mut numbers: Vec<i32> = Vec::new();
    while text.skip_spaces(&mut p) != 0 {
        let start = p;
        let c = text.at(p);
        if c == b'+' || c == b'-' {
            match text.offset(&mut p, false).filter(|_| has_time) {
                Some(found) => {
                    offset = found;
                    local = false;
                }
                None => {
                    p = start + 1;
                    if let Some(value) = text.digits(&mut p, 1, 0) {
                        if c == b'-' && value == 0 {
                            return None;
                        }
                        fields[0] = if c == b'-' { -value } else { value };
                        has_year = true;
                    }
                }
            }
        } else if let Some(value) = text.digits(&mut p, 1, 0) {
            if text.skip_char(&mut p, b':') {
                fields[3] = value;
                fields[4] = text.digits(&mut p, 1, 2)?;
                if text.skip_char(&mut p, b':') {
                    fields[5] = text.digits(&mut p, 1, 2)?;
                    text.milliseconds(&mut p, &mut fields[6]);
                }
                has_time = true;
                if matches!(text.at(p), b'+' | b'-')
                    && let Some(found) = text.offset(&mut p, false)
                {
                    offset = found;
                    local = false;
                }
            } else if p - start > 2 && !has_year {
                fields[0] = value;
                has_year = true;
            } else if !(1..=31).contains(&value) && !has_year {
                fields[0] = full_year(value);
                has_year = true;
            } else {
                if numbers.len() == 3 {
                    return None;
                }
                numbers.push(value);
            }
        } else if let Some(month) = text.month(&mut p) {
            fields[1] = month;
            has_month = true;
            text.skip_until(&mut p, b"0123456789 -/(");
        } else if has_time && text.matches(&mut p, b"PM") {
            if fields[3] < 12 {
                fields[3] += 12;
            }
            continue;
        } else if has_time && text.matches(&mut p, b"AM") {
            if fields[3] == 12 {
                fields[3] -= 12;
            }
            continue;
        } else if let Some((_, zone)) = ZONES
            .iter()
            .find(|(name, _)| text.matches(&mut p, name.as_bytes()))
        {
            offset = *zone;
            local = false;
            continue;
        } else if c == b'(' {
            // A comment in parentheses, which may nest.
            let mut level = 0;
            while text.at(p) != 0 {
                let c = text.at(p);
                p += 1;
                level += i32::from(c == b'(') - i32::from(c == b')');
                if level == 0 {
                    break;
                }
            }
            if level > 0 {
                return None;
            }
        } else if c == b')' {
            return None;
        } else {
            if has_year || has_month || has_time || !numbers.is_empty() {
                return None;
            }
            // A word before the date, such as the day of the week.
            text.skip_until(&mut p, b" -/(");
        }
        text.skip_separators(&mut p);
    }
    if numbers.len() + usize::from(has_year) + usize::from(has_month) > 3 {
        return None;
    }
    match numbers[..] {
        [] if !has_year => return None,
        [] => {}
        [first] if has_month => fields[2] = first,
        [first] => fields[1] = first,
        [first, second] if has_year => (fields[1], fields[2]) = (first, second),
        [first, second] if has_month => (fields[0], fields[2]) = (full_year(second), first),
        [first, second] => (fields[1], fields[2]) = (first, second),
        [first, second, third] => {
            (fields[0], fields[1], fields[2]) = (full_year(third), first, second);
        }
        _ => return None,
    }
    if fields[1] < 1 || fields[2] < 1 {
        return None;
    }
    fields[1] -= 1;
    Some(Parsed {
        fields,
        offset,
        local,
    })
}
