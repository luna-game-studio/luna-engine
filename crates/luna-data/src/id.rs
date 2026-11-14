//! Asset ids: 50 bits, written as 10 lower-case Crockford base 32 characters, most significant
//! first. 50 bits fit a JavaScript number exactly.

use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::BuildHasher;

use crate::{Diagnostic, Pos};

const DIGITS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
const BITS: u32 = 50;

/// An asset's id, below 2^50. 0 marks "no id" and is never drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId(u64);

impl AssetId {
    /// The id with these bits; none at 2^50 or above.
    pub fn from_bits(bits: u64) -> Option<AssetId> {
        (bits < 1 << BITS).then_some(AssetId(bits))
    }

    pub fn bits(self) -> u64 {
        self.0
    }

    /// Reads the 10-character form.
    pub fn parse(text: &str) -> Result<AssetId, Diagnostic> {
        let bad = || {
            Diagnostic::new(
                Pos::NONE,
                format!(
                    "`{text}` is not an asset id: 10 characters of 0-9 and a-z without i, l, o, u"
                ),
            )
        };
        if text.len() != 10 {
            return Err(bad());
        }
        let mut bits = 0;
        for c in text.bytes() {
            let d = DIGITS.iter().position(|&x| x == c).ok_or_else(bad)?;
            bits = bits << 5 | d as u64;
        }
        Ok(AssetId(bits))
    }

    /// A new random nonzero id, drawn again while `taken` says it is in use. The draws are
    /// seeded from the operating system's random source.
    pub fn new_random(taken: impl Fn(u64) -> bool) -> AssetId {
        loop {
            // Each `RandomState` hashes with fresh keys derived from the OS-seeded ones.
            // shortcut: wasm32-unknown-unknown has no OS seed, so draws repeat between page
            // loads; draw ids in a browser only once tools run there.
            let bits = RandomState::new().hash_one(0u8) >> (64 - BITS);
            if bits != 0 && !taken(bits) {
                return AssetId(bits);
            }
        }
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let text: String = (0..10)
            .rev()
            .map(|k| DIGITS[(self.0 >> (5 * k)) as usize & 31] as char)
            .collect();
        f.write_str(&text)
    }
}
