//! Knuth-Liang hyphenation from TeX patterns.

use std::collections::HashMap;

/// Hyphenation points of words from TeX patterns, e.g. hyph-utf8's `hyph-en-us.pat.txt`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hyphenator {
    /// Letters → the value before each letter and after the last.
    patterns: HashMap<String, Vec<u8>>,
    /// Lower-case word → its break positions.
    exceptions: HashMap<String, Vec<u32>>,
    max_len: usize,
    /// Characters kept before the first break.
    pub left_min: u32,
    /// Characters kept after the last break.
    pub right_min: u32,
}

impl Hyphenator {
    /// `patterns` (e.g. `hy3ph 1na`) and `exceptions` (e.g. `ta-ble`) are whitespace separated,
    /// lower case. Two characters stay before a break and three after it, as TeX's English.
    pub fn new(patterns: &str, exceptions: &str) -> Self {
        let mut out = Self {
            left_min: 2,
            right_min: 3,
            ..Default::default()
        };
        for pattern in patterns.split_whitespace() {
            let mut letters = String::new();
            let mut values = vec![0];
            for c in pattern.chars() {
                match c.to_digit(10) {
                    Some(d) => *values.last_mut().unwrap() = d as u8,
                    None => {
                        letters.push(c);
                        values.push(0);
                    }
                }
            }
            out.max_len = out.max_len.max(letters.chars().count());
            out.patterns.insert(letters, values);
        }
        for word in exceptions.split_whitespace() {
            let mut breaks = Vec::new();
            let mut letters = String::new();
            for c in word.chars() {
                if c == '-' {
                    breaks.push(letters.chars().count() as u32);
                } else {
                    letters.push(c);
                }
            }
            out.exceptions.insert(letters, breaks);
        }
        out
    }

    /// Character positions inside `word` where it may break with a hyphen, ascending.
    pub fn hyphenate(&self, word: &str) -> Vec<u32> {
        let lower = crate::strings::to_lower(word, None);
        let len = word.chars().count();
        // Lower-casing that changes the length would misplace the breaks.
        if lower.chars().count() != len {
            return Vec::new();
        }
        if let Some(breaks) = self.exceptions.get(&lower) {
            return breaks.clone();
        }
        let dotted: Vec<char> = format!(".{lower}.").chars().collect();
        // values[k]: the value between dotted characters k - 1 and k.
        let mut values = vec![0u8; dotted.len() + 1];
        let mut key = String::new();
        for start in 0..dotted.len() {
            key.clear();
            for end in start..dotted.len().min(start + self.max_len) {
                key.push(dotted[end]);
                if let Some(v) = self.patterns.get(&key) {
                    for (k, &v) in v.iter().enumerate() {
                        values[start + k] = values[start + k].max(v);
                    }
                }
            }
        }
        // Word position p is dotted position p + 1.
        let len = len as u32;
        (self.left_min.max(1)..len)
            .filter(|&p| p + self.right_min <= len && values[p as usize + 1] % 2 == 1)
            .collect()
    }
}
