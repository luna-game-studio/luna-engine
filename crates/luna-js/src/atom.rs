//! Atoms: 32-bit names for property keys. An integer below 2^31 is its own atom; a string or
//! a symbol has an entry in its runtime's table, and equal strings share one.
//!
//! An entry lives while something besides the table refers to its string or its symbol:
//! [`AtomTable::sweep`] drops the others and gives their ids to later entries. So an id is
//! kept past the call that made it only inside a [`Name`], which holds that reference.

#![forbid(unsafe_code)]

use crate::limits::CELLS_PER_UNIT;
use std::fmt;

use crate::heap::{Accounted, Copier, Heap, Kind, Nothing, Ref, Trace, Tracer, Value};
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
    pub const DEFAULT: Atom = Atom(27);
    pub const NUMBER: Atom = Atom(28);
    pub const STRING: Atom = Atom(29);
    pub const UNDEFINED: Atom = Atom(30);
    pub const OBJECT: Atom = Atom(31);
    pub const FUNCTION: Atom = Atom(32);
    pub const BOOLEAN: Atom = Atom(33);
    pub const SYMBOL: Atom = Atom(34);
    pub const BIGINT: Atom = Atom(35);
    pub const NULL: Atom = Atom(36);
    pub const TRUE: Atom = Atom(37);
    pub const FALSE: Atom = Atom(38);
    pub const NAN: Atom = Atom(39);
    pub const INFINITY: Atom = Atom(40);
    pub const ARGUMENTS: Atom = Atom(41);
    pub const CALLEE: Atom = Atom(42);
    pub const STACK: Atom = Atom(43);
    pub const CAUSE: Atom = Atom(44);
    pub const ERRORS: Atom = Atom(45);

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

    /// Whether the atom needs no entry kept for it: an integer, or one of the names and
    /// symbols every table starts with.
    pub const fn is_fixed(self) -> bool {
        self.0 & INDEX != 0 || (self.0 as usize) < FIXED
    }
}

/// An atom together with the reference that keeps its entry in the table: what a shape, a
/// function's constants or any other holder stores for a property key.
#[derive(Clone)]
pub struct Name {
    atom: Atom,
    /// The entry's string or symbol; `undefined` for an atom that needs none.
    hold: Value,
}

impl Name {
    /// The name of an atom that needs no entry kept: an integer, or a predefined one.
    pub fn fixed(atom: Atom) -> Name {
        assert!(atom.is_fixed(), "only a table gives the name of its entry");
        let hold = Value::UNDEFINED;
        Name { atom, hold }
    }

    /// The name of the integer `index`, when it is below 2^31.
    pub fn index(index: u32) -> Option<Name> {
        Atom::from_index(index).map(Name::fixed)
    }

    /// The name's copy for the heap `copier` copies into, whose atoms are this one's.
    pub fn copy(&self, copier: &mut Copier<'_>) -> Name {
        Name {
            atom: self.atom,
            hold: copier.value(&self.hold),
        }
    }

    /// The atom, good for as long as this name or a clone of it lives.
    pub fn atom(&self) -> Atom {
        self.atom
    }

    /// The symbol, when the name is one that a table made.
    pub fn symbol(&self) -> Option<Symbol> {
        Symbol::from_value(&self.hold)
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Name) -> bool {
        self.atom == other.atom
    }
}

impl PartialEq<Atom> for Name {
    fn eq(&self, other: &Atom) -> bool {
        self.atom == *other
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.atom.fmt(f)
    }
}

/// The payload of a symbol's cell.
struct SymbolData {
    atom: Atom,
    /// Whether the symbol is a class's private name: a key no list of own keys has.
    private: bool,
    description: Option<JsString>,
}

impl Accounted for SymbolData {
    const SIZE: u64 = 48;
}

impl Trace for SymbolData {
    type Holds = Nothing;
    const KIND: Kind = Kind::Symbol;

    fn trace(&self, _: &mut Tracer<'_>) {}

    const COPIES: bool = true;

    fn copy(&self, copier: &mut Copier<'_>) -> SymbolData {
        SymbolData {
            atom: self.atom,
            private: self.private,
            description: self.description.as_ref().map(|d| d.copy(copier)),
        }
    }
}

/// A symbol: a property key equal to no other. Cloning it takes another reference to the
/// same cell.
#[derive(Clone)]
pub struct Symbol(Ref<SymbolData>);

impl Symbol {
    /// The symbol's copy for the heap `copier` copies into.
    pub fn copy(&self, copier: &mut Copier<'_>) -> Symbol {
        Symbol(copier.cell(&self.0))
    }

    /// The symbol `value` refers to, when it refers to one.
    pub fn from_value(value: &Value) -> Option<Symbol> {
        value.to_ref().map(Symbol)
    }

    /// Whether the symbol is a class's private name.
    pub fn is_private(&self) -> bool {
        self.0.private
    }

    /// The description the symbol was made with.
    pub fn description(&self) -> Option<&JsString> {
        self.0.description.as_ref()
    }

    /// The symbol as a property key.
    pub fn name(&self) -> Name {
        Name {
            atom: self.0.atom,
            hold: self.clone().into(),
        }
    }
}

impl From<Symbol> for Value {
    fn from(symbol: Symbol) -> Value {
        symbol.0.into()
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

/// The strings of the predefined names after the symbols, in the order of their ids.
const MORE_NAMES: [&str; 19] = [
    "default",
    "number",
    "string",
    "undefined",
    "object",
    "function",
    "boolean",
    "symbol",
    "bigint",
    "null",
    "true",
    "false",
    "NaN",
    "Infinity",
    "arguments",
    "callee",
    "stack",
    "cause",
    "errors",
];

/// How many atoms every table starts with and never drops.
const FIXED: usize = NAMES.len() + SYMBOLS.len() + MORE_NAMES.len();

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
    Symbol(Symbol),
}

/// A slot of [`AtomTable::slots`] that holds no id.
const EMPTY: u32 = u32::MAX;

/// How many probes a lookup of a string makes before each further one is charged as fuel.
const FREE_PROBES: u64 = 4;

/// The atoms of one runtime.
pub struct AtomTable {
    /// Where the atom of each string that has one is: open addressing on the string's hash,
    /// probed linearly, a slot holding an id or `EMPTY`, never more than half of them full.
    /// The hash is QuickJS's, which a script can make collide: the probes past the fourth
    /// of each lookup are counted and the runtime charges them as fuel.
    slots: Vec<u32>,
    /// How many slots hold an id.
    used: usize,
    /// The probes to charge.
    excess: u64,
    /// What each atom that is not an integer stands for, by its id; `None` where an entry
    /// was dropped and its id waits for the next one.
    entries: Vec<Option<Entry>>,
    /// The ids of the dropped entries.
    free: Vec<u32>,
}

impl AtomTable {
    /// The table's copy for the heap `copier` copies into: the same ids for the same keys.
    pub(crate) fn copy(&self, copier: &mut Copier<'_>) -> AtomTable {
        let entries = self.entries.iter().map(|entry| {
            entry.as_ref().map(|entry| match entry {
                Entry::String(string) => Entry::String(string.copy(copier)),
                Entry::Symbol(symbol) => Entry::Symbol(symbol.copy(copier)),
            })
        });
        AtomTable {
            slots: self.slots.clone(),
            used: self.used,
            excess: 0,
            entries: entries.collect(),
            free: self.free.clone(),
        }
    }

    /// A table with the predefined names and well-known symbols, whose strings are
    /// allocated in `heap`.
    pub fn new(heap: &mut Heap) -> AtomTable {
        let mut table = AtomTable {
            slots: vec![EMPTY; 256],
            used: 0,
            excess: 0,
            entries: Vec::new(),
            free: Vec::new(),
        };
        for name in NAMES {
            table.intern(&JsString::from_str(heap, name));
        }
        for description in SYMBOLS {
            let description = JsString::from_str(heap, description);
            table.symbol(heap, Some(description));
        }
        for name in MORE_NAMES {
            table.intern(&JsString::from_str(heap, name));
        }
        table
    }

    /// The name of the property key `string`: an integer when `string` is the canonical text
    /// of one below 2^31, else the string's entry, made on its first use.
    pub fn intern(&mut self, string: &JsString) -> Name {
        if let Some(atom) = array_index(string).and_then(Atom::from_index) {
            return Name::fixed(atom);
        }
        let slot = match self.find(string) {
            Ok(atom) => return self.name(atom),
            Err(slot) => slot,
        };
        let atom = self.push(|_| Entry::String(string.clone()));
        self.slots[slot] = atom.0;
        self.used += 1;
        if self.used * 2 > self.slots.len() {
            self.rebuild(self.slots.len() * 2);
        }
        let hold = string.clone().into();
        Name { atom, hold }
    }

    /// The atom of `string`, or the empty slot where it goes.
    fn find(&mut self, string: &JsString) -> Result<Atom, usize> {
        let mask = self.slots.len() - 1;
        // The hash's bits are mixed first, so hashes that differ in their low bits only, as
        // those of names that differ in their last character do, do not fill neighbouring
        // slots and probe through them.
        let bits = self.slots.len().trailing_zeros();
        let mixed = u64::from(string.hash()).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut slot = (mixed >> (64 - bits).min(63)) as usize & mask;
        let (mut probes, mut compared): (u64, u64) = (0, 0);
        let found = loop {
            let id = self.slots[slot];
            if id == EMPTY {
                break Err(slot);
            }
            if let Some(Entry::String(held)) = &self.entries[id as usize]
                && held.hash() == string.hash()
            {
                // A comparison of contents reads up to the whole name: a unit for each 64
                // code units of it, free probes or not.
                compared += held.comparison_units(string, false);
                if held == string {
                    break Ok(Atom(id));
                }
            }
            slot = (slot + 1) & mask;
            probes += 1;
        };
        self.excess += probes.saturating_sub(FREE_PROBES) + compared;
        found
    }

    /// Places every string's id again, in `size` slots.
    fn rebuild(&mut self, size: usize) {
        self.slots = vec![EMPTY; size];
        self.used = 0;
        for id in 0..self.entries.len() {
            let string = match &self.entries[id] {
                Some(Entry::String(string)) => string.clone(),
                _ => continue,
            };
            let slot = self.find(&string).expect_err("each string has one entry");
            self.slots[slot] = id as u32;
            self.used += 1;
        }
    }

    /// The probes past the fourth of each lookup since the last time this was asked.
    pub(crate) fn owes(&self) -> bool {
        self.excess != 0
    }

    pub(crate) fn take_excess(&mut self) -> u64 {
        std::mem::take(&mut self.excess)
    }

    /// A new symbol: a key equal to no other, whatever its description.
    pub fn symbol(&mut self, heap: &mut Heap, description: Option<JsString>) -> Symbol {
        self.new_symbol(heap, description, false)
    }

    /// A new private name of a class, described by its text (`#x`).
    pub fn private_symbol(&mut self, heap: &mut Heap, description: JsString) -> Symbol {
        self.new_symbol(heap, Some(description), true)
    }

    fn new_symbol(
        &mut self,
        heap: &mut Heap,
        description: Option<JsString>,
        private: bool,
    ) -> Symbol {
        let mut symbol = None;
        self.push(|atom| {
            let data = SymbolData {
                atom,
                private,
                description,
            };
            let made = Symbol(heap.alloc(data));
            symbol = Some(made.clone());
            Entry::Symbol(made)
        });
        symbol.expect("the entry was made")
    }

    fn push(&mut self, entry: impl FnOnce(Atom) -> Entry) -> Atom {
        if let Some(id) = self.free.pop() {
            self.entries[id as usize] = Some(entry(Atom(id)));
            return Atom(id);
        }
        let id = u32::try_from(self.entries.len()).ok();
        let id = id.filter(|id| *id < INDEX).expect("fewer than 2^31 atoms");
        self.entries.push(Some(entry(Atom(id))));
        Atom(id)
    }

    /// What `atom` stands for. `atom` is an atom of this table that a [`Name`] holds, or one
    /// that needs none.
    pub fn key(&self, atom: Atom) -> Key<'_> {
        match atom.index() {
            Some(index) => Key::Index(index),
            None => match self.entries[atom.0 as usize].as_ref() {
                Some(Entry::String(string)) => Key::String(string),
                Some(Entry::Symbol(symbol)) => Key::Symbol(symbol.description()),
                None => panic!("the atom outlived its name"),
            },
        }
    }

    /// The name of `atom`, which a [`Name`] holds already or which needs none.
    pub fn name(&self, atom: Atom) -> Name {
        if atom.is_fixed() {
            return Name::fixed(atom);
        }
        let hold = match self.entries[atom.0 as usize].as_ref() {
            Some(Entry::String(string)) => string.clone().into(),
            Some(Entry::Symbol(symbol)) => symbol.clone().into(),
            None => panic!("the atom outlived its name"),
        };
        Name { atom, hold }
    }

    /// The symbol `atom` stands for, when it stands for one.
    pub fn as_symbol(&self, atom: Atom) -> Option<Symbol> {
        match self.entries.get(atom.0 as usize)?.as_ref()? {
            Entry::Symbol(symbol) => Some(symbol.clone()),
            Entry::String(_) => None,
        }
    }

    /// Drops every entry that nothing but this table refers to, in the order of the ids,
    /// and keeps the ids for the entries made next. The predefined ones stay. The entries
    /// visited, and the slots of a rebuild, are owed as fuel at the cycle passes' rate.
    pub fn sweep(&mut self) {
        let mut visited = (self.entries.len() - FIXED) as u64;
        let mut strings = false;
        for id in FIXED..self.entries.len() {
            let unused = match &self.entries[id] {
                Some(Entry::String(string)) => string.references() == 1,
                Some(Entry::Symbol(symbol)) => symbol.0.count() == 1,
                None => false,
            };
            if unused {
                strings |= matches!(self.entries[id].take(), Some(Entry::String(_)));
                self.free.push(id as u32);
            }
        }
        if strings {
            visited += self.slots.len() as u64;
            self.rebuild(self.slots.len());
        }
        self.excess += visited.div_ceil(CELLS_PER_UNIT);
    }

    /// How many entries the table has.
    pub fn len(&self) -> usize {
        self.entries.len() - self.free.len()
    }

    /// Whether the table has no entry, which it never is: the predefined ones stay.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The integer below 2^32 whose canonical text `string` is: decimal digits without a sign,
/// and no leading zero but in "0".
pub fn array_index(string: &JsString) -> Option<u32> {
    if string.is_empty() || string.len() > 10 || (string.unit(0) == Some(0x30) && string.len() > 1)
    {
        return None;
    }
    string.units().try_fold(0_u32, |index, unit| {
        let digit = char::from_u32(u32::from(unit))?.to_digit(10)?;
        index.checked_mul(10)?.checked_add(digit)
    })
}
