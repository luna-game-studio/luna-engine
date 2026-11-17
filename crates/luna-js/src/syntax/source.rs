//! A text in WTF-8: UTF-8 in which a lone surrogate is the three bytes UTF-8 would give its
//! code point, so that any JavaScript string is source as it is. Positions are byte offsets;
//! a `line:column` counts UTF-16 code units.

use std::borrow::Cow;

/// A text the parser reads.
#[derive(Clone, Debug)]
pub struct Source<'t> {
    text: Cow<'t, [u8]>,
}

/// Why bytes are not a [`Source`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SourceError {
    /// The text is longer than 4 GiB, past what a span's `u32` reaches.
    TooLong,
    /// The bytes are not WTF-8, at this offset.
    NotWtf8(u32),
}

/// A place in a text: the line and the column in UTF-16 code units, both counted from 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LineColumn {
    pub line: u32,
    pub column: u32,
}

fn checked_len(len: usize) -> Result<(), SourceError> {
    match u32::try_from(len) {
        Ok(_) => Ok(()),
        Err(_) => Err(SourceError::TooLong),
    }
}

impl<'t> Source<'t> {
    /// A text in UTF-8, which is WTF-8 as it is.
    pub fn new(text: &'t str) -> Result<Source<'t>, SourceError> {
        checked_len(text.len())?;
        Ok(Source {
            text: Cow::Borrowed(text.as_bytes()),
        })
    }

    /// Bytes that are WTF-8, checked: refused when one is not, or when there are too many.
    pub fn from_wtf8(bytes: &'t [u8]) -> Result<Source<'t>, SourceError> {
        checked_len(bytes.len())?;
        if let Err(error) = std::str::from_utf8(bytes) {
            check_wtf8(bytes, error.valid_up_to())?;
        }
        Ok(Source {
            text: Cow::Borrowed(bytes),
        })
    }

    /// A string of UTF-16 code units, converted: at most three bytes a unit.
    pub fn from_utf16(units: &[u16]) -> Result<Source<'static>, SourceError> {
        checked_len(units.len().saturating_mul(3))?;
        let mut text = Vec::with_capacity(wtf8_len(units.iter().copied()));
        push_utf16(&mut text, units.iter().copied());
        Ok(Source {
            text: Cow::Owned(text),
        })
    }

    /// A string of Latin-1 bytes, converted: at most two bytes a byte.
    pub fn from_latin1(bytes: &[u8]) -> Result<Source<'static>, SourceError> {
        checked_len(bytes.len().saturating_mul(2))?;
        let mut text = Vec::with_capacity(bytes.len() * 2);
        for byte in bytes {
            push_code_point(&mut text, u32::from(*byte));
        }
        Ok(Source {
            text: Cow::Owned(text),
        })
    }

    /// The text's bytes.
    pub fn text(&self) -> &[u8] {
        &self.text
    }

    /// The length of the text in bytes.
    pub fn len(&self) -> u32 {
        self.text.len() as u32
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The bytes from `start` to `end` as UTF-16 code units, as a function's `toString`
    /// returns its source text.
    pub fn to_utf16(&self, start: u32, end: u32) -> Vec<u16> {
        to_utf16(&self.text[start as usize..end as usize])
    }

    /// The line and the column of `offset`, found by reading the text from its start.
    pub fn position(&self, offset: u32) -> LineColumn {
        let mut line_start = 0;
        let mut line = 1;
        let mut at = 0;
        let end = (offset as usize).min(self.text.len());
        while at < end {
            let (code, len) = decode(&self.text, at);
            at += len;
            let terminator = match code {
                0x0D => self.text.get(at) != Some(&b'\n'),
                0x0A | 0x2028 | 0x2029 => true,
                _ => false,
            };
            if terminator && at <= end {
                line += 1;
                line_start = at;
            }
        }
        LineColumn {
            line,
            column: units_between(&self.text, line_start, end) + 1,
        }
    }
}

/// The line and the column of `offset` in `text`, with `lines` the offsets where its lines
/// after the first start.
pub(super) fn position(text: &[u8], lines: &[u32], offset: u32) -> LineColumn {
    let index = lines.partition_point(|start| *start <= offset);
    let line_start = match index {
        0 => 0,
        _ => lines[index - 1] as usize,
    };
    let end = (offset as usize).min(text.len());
    LineColumn {
        line: index as u32 + 1,
        column: units_between(text, line_start, end) + 1,
    }
}

/// How many UTF-16 code units the WTF-8 bytes from `start` to `end` hold.
fn units_between(text: &[u8], start: usize, end: usize) -> u32 {
    let bytes = &text[start.min(end)..end];
    // A byte that starts a sequence is one unit; one that starts a four-byte sequence, two.
    let starts = bytes.iter().filter(|byte| (**byte & 0xC0) != 0x80).count();
    let fours = bytes.iter().filter(|byte| **byte >= 0xF0).count();
    (starts + fours) as u32
}

/// Fails at the first sequence of `bytes`, from `from` on, that is not WTF-8: UTF-8, or the
/// three bytes of a surrogate that is not the first half of a pair followed by the second.
fn check_wtf8(bytes: &[u8], from: usize) -> Result<(), SourceError> {
    let mut at = from;
    let mut after_high = None;
    while at < bytes.len() {
        match std::str::from_utf8(&bytes[at..]) {
            Ok(_) => return Ok(()),
            Err(error) => {
                let bad = at + error.valid_up_to();
                if error.valid_up_to() > 0 {
                    after_high = None;
                }
                let surrogate = match bytes.get(bad..bad + 3) {
                    Some([0xED, second @ 0xA0..=0xBF, third @ 0x80..=0xBF]) => {
                        Some(0xD000 | (u32::from(second & 0x3F) << 6) | u32::from(third & 0x3F))
                    }
                    _ => None,
                };
                match surrogate {
                    // A low half right after a high half is a pair spelled in halves.
                    Some(0xDC00..=0xDFFF) if after_high == Some(bad) => {
                        return Err(SourceError::NotWtf8((bad - 3) as u32));
                    }
                    Some(code) => {
                        at = bad + 3;
                        after_high = (code < 0xDC00).then_some(at);
                    }
                    None => return Err(SourceError::NotWtf8(bad as u32)),
                }
            }
        }
    }
    Ok(())
}

/// Appends `code`, a code point or a lone surrogate, in WTF-8.
/// Appends `units`, UTF-16 code units, to `text` as WTF-8: a lone surrogate as the three
/// bytes of its code point.
pub fn push_utf16(text: &mut Vec<u8>, units: impl IntoIterator<Item = u16>) {
    for decoded in char::decode_utf16(units) {
        let code = match decoded {
            Ok(char) => char as u32,
            Err(lone) => u32::from(lone.unpaired_surrogate()),
        };
        push_code_point(text, code);
    }
}

/// How many bytes of WTF-8 `units`, UTF-16 code units, are.
pub fn wtf8_len(units: impl IntoIterator<Item = u16>) -> usize {
    char::decode_utf16(units)
        .map(|decoded| decoded.map_or(3, char::len_utf8))
        .sum()
}

pub(super) fn push_code_point(text: &mut Vec<u8>, code: u32) {
    match code {
        0..=0x7F => text.push(code as u8),
        0x80..=0x7FF => text.extend([0xC0 | (code >> 6) as u8, 0x80 | (code & 0x3F) as u8]),
        0x800..=0xFFFF => text.extend([
            0xE0 | (code >> 12) as u8,
            0x80 | ((code >> 6) & 0x3F) as u8,
            0x80 | (code & 0x3F) as u8,
        ]),
        _ => text.extend([
            0xF0 | (code >> 18) as u8,
            0x80 | ((code >> 12) & 0x3F) as u8,
            0x80 | ((code >> 6) & 0x3F) as u8,
            0x80 | (code & 0x3F) as u8,
        ]),
    }
}

/// The code point or lone surrogate at `at` in WTF-8 `text`, and its length in bytes.
pub(super) fn decode(text: &[u8], at: usize) -> (u32, usize) {
    let byte = text[at];
    let rest = |n: usize| -> u32 {
        (1..n).fold(0, |code, i| {
            (code << 6) | u32::from(text.get(at + i).copied().unwrap_or(0x80) & 0x3F)
        })
    };
    match byte {
        0..=0x7F => (u32::from(byte), 1),
        0xC0..=0xDF => ((u32::from(byte & 0x1F) << 6) | rest(2), 2),
        0xE0..=0xEF => ((u32::from(byte & 0x0F) << 12) | rest(3), 3),
        0xF0..=0xF7 => ((u32::from(byte & 0x07) << 18) | rest(4), 4),
        // A byte that starts nothing: checked text has none.
        _ => (0xFFFD, 1),
    }
}

/// WTF-8 bytes as UTF-16 code units.
pub(super) fn to_utf16(bytes: &[u8]) -> Vec<u16> {
    let mut units = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let (code, len) = decode(bytes, at);
        at += len;
        match code {
            0x10000.. => {
                let code = code - 0x10000;
                units.extend([0xD800 | (code >> 10) as u16, 0xDC00 | (code & 0x3FF) as u16]);
            }
            _ => units.push(code as u16),
        }
    }
    units
}
