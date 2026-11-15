//! Atoms: 32-bit names for property keys. An integer below 2^31 is its own atom; a string or
//! a symbol has an entry in its runtime's table, and equal strings share one.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::heap::Heap;
use crate::string::JsString;

/// The bit that marks an atom as an integer.
const INDEX: u32 = 1 << 31;

/// A property key as 32 bits: an integer below 2^31, or a string or a symbol of one
/// [`AtomTable`]. Two atoms of one table are equal exactly when their keys are.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Atom(u32);

impl Atom {
    // The names every table starts with. Their ids never change: a new one is added after
    // the last.
    pub const EMPTY: Atom = Atom(0);
    pub const LENGTH: Atom = Atom(1);
    pub const NAME: Atom = Atom(2);
    pub const PROTOTYPE: Atom = Atom(3);
    pub const CONSTRUCTOR: Atom = Atom(4);
    pub const VALUE: Atom = Atom(5);
    pub const WRITABLE: Atom = Atom(6);
    pub const ENUMERABLE: Atom = Atom(7);
    pub const CONFIGURABLE: Atom = Atom(8);
    pub const GET: Atom = Atom(9);
    pub const SET: Atom = Atom(10);
    pub const TO_STRING: Atom = Atom(11);
    pub const VALUE_OF: Atom = Atom(12);
    pub const MESSAGE: Atom = Atom(13);
    pub const SYMBOL_ASYNC_ITERATOR: Atom = Atom(14);
    pub const SYMBOL_HAS_INSTANCE: Atom = Atom(15);
    pub const SYMBOL_IS_CONCAT_SPREADABLE: Atom = Atom(16);
    pub const SYMBOL_ITERATOR: Atom = Atom(17);
    pub const SYMBOL_MATCH: Atom = Atom(18);
    pub const SYMBOL_MATCH_ALL: Atom = Atom(19);
    pub const SYMBOL_REPLACE: Atom = Atom(20);
    pub const SYMBOL_SEARCH: Atom = Atom(21);
    pub const SYMBOL_SPECIES: Atom = Atom(22);
    pub const SYMBOL_SPLIT: Atom = Atom(23);
    pub const SYMBOL_TO_PRIMITIVE: Atom = Atom(24);
    pub const SYMBOL_TO_STRING_TAG: Atom = Atom(25);
    pub const SYMBOL_UNSCOPABLES: Atom = Atom(26);

    /// The atom of the integer `index`, when it is below 2^31.
    pub const fn from_index(index: u32) -> Option<Atom> {
        if index < INDEX {
            Some(Atom(index | INDEX))
        } else {
            None
        }
    }

    /// The integer, when the atom is one.
    pub const fn index(self) -> Option<u32> {
        if self.0 & INDEX != 0 {
            Some(self.0 & !INDEX)
        } else {
            None
        }
    }

    /// The 32 bits: an integer with the top bit set, else a position in the table.
    pub const fn id(self) -> u32 {
        self.0
    }
}

/// The strings of the predefined names, in the order of their ids.
const NAMES: [&str; 14] = [
    "",
    "length",
    "name",
    "prototype",
    "constructor",
    "value",
    "writable",
    "enumerable",
    "configurable",
    "get",
    "set",
    "toString",
    "valueOf",
    "message",
];

/// The descriptions of the well-known symbols, in the order of their ids after the names.
const SYMBOLS: [&str; 13] = [
    "Symbol.asyncIterator",
    "Symbol.hasInstance",
    "Symbol.isConcatSpreadable",
    "Symbol.iterator",
    "Symbol.match",
    "Symbol.matchAll",
    "Symbol.replace",
    "Symbol.search",
    "Symbol.species",
    "Symbol.split",
    "Symbol.toPrimitive",
    "Symbol.toStringTag",
    "Symbol.unscopables",
];

/// What an atom stands for.
pub enum Key<'a> {
    /// An integer below 2^31.
    Index(u32),
    /// A string that is not the canonical text of such an integer.
    String(&'a JsString),
    /// A symbol, with its description if it has one.
    Symbol(Option<&'a JsString>),
}

enum Entry {
    String(JsString),
    Symbol(Option<JsString>),
}

/// The atoms of one runtime.
pub struct AtomTable {
    /// What each atom that is not an integer stands for, by its id.
    // shortcut: an entry stays for the life of the table, so a program that keeps making
    // new property names grows it; give entries a count of their users, or sweep the
    // strings only the table holds, when objects can drop the names they use.
    entries: Vec<Entry>,
    strings: HashMap<JsString, Atom>,
}

impl AtomTable {
    /// A table with the predefined names and well-known symbols, whose strings are
    /// allocated in `heap`.
    pub fn new(heap: &mut Heap) -> AtomTable {
        let mut table = AtomTable {
            entries: Vec::new(),
            strings: HashMap::new(),
        };
        for name in NAMES {
            table.intern(&JsString::from_str(heap, name));
        }
        for description in SYMBOLS {
            table.symbol(Some(JsString::from_str(heap, description)));
        }
        table
    }

    /// The atom of the property key `string`: an integer when `string` is the canonical text
    /// of one below 2^31, else the string's entry, made on its first use.
    pub fn intern(&mut self, string: &JsString) -> Atom {
        if let Some(atom) = index(string).and_then(Atom::from_index) {
            return atom;
        }
        if let Some(atom) = self.strings.get(string) {
            return *atom;
        }
        let atom = self.push(Entry::String(string.clone()));
        self.strings.insert(string.clone(), atom);
        atom
    }

    /// A new symbol: an atom equal to no other, whatever its description.
    pub fn symbol(&mut self, description: Option<JsString>) -> Atom {
        self.push(Entry::Symbol(description))
    }

    fn push(&mut self, entry: Entry) -> Atom {
        let id = u32::try_from(self.entries.len()).ok();
        let id = id.filter(|id| *id < INDEX).expect("fewer than 2^31 atoms");
        self.entries.push(entry);
        Atom(id)
    }

    /// What `atom`, an atom of this table, stands for.
    pub fn key(&self, atom: Atom) -> Key<'_> {
        match atom.index() {
            Some(index) => Key::Index(index),
            None => match &self.entries[atom.0 as usize] {
                Entry::String(string) => Key::String(string),
                Entry::Symbol(description) => Key::Symbol(description.as_ref()),
            },
        }
    }
}

/// The integer below 2^32 whose canonical text `string` is: decimal digits without a sign,
/// and no leading zero but in "0".
fn index(string: &JsString) -> Option<u32> {
    if string.is_empty() || string.len() > 10 || (string.unit(0) == Some(0x30) && string.len() > 1)
    {
        return None;
    }
    string.units().try_fold(0_u32, |index, unit| {
        let digit = char::from_u32(u32::from(unit))?.to_digit(10)?;
        index.checked_mul(10)?.checked_add(digit)
    })
}
