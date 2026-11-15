//! A runtime: one heap with its atoms and shapes, and the realms that run in it.

#![forbid(unsafe_code)]

use crate::atom::{AtomTable, Name, Symbol};
use crate::heap::{Heap, Ref, Value};
use crate::realm::Realm;
use crate::shape::Shapes;
use crate::string::JsString;

/// A value that was thrown and not caught yet.
#[derive(Debug)]
pub struct Exception {
    /// What was thrown.
    pub value: Value,
}

impl Exception {
    /// `value`, thrown.
    pub fn new(value: Value) -> Exception {
        Exception { value }
    }
}

/// A runtime.
pub struct Runtime {
    /// The cells of every realm of this runtime.
    pub heap: Heap,
    /// The property keys in use.
    pub atoms: AtomTable,
    pub(crate) shapes: Shapes,
    /// How many cycle passes the heap had run when the atoms were last swept.
    swept: u64,
    /// The realm of the function that is running, or the first realm.
    pub(crate) realm: Option<Ref<Realm>>,
}

impl Runtime {
    /// A runtime with no realm yet.
    pub fn new() -> Runtime {
        let mut heap = Heap::new();
        let atoms = AtomTable::new(&mut heap);
        let shapes = Shapes::new(&mut heap);
        Runtime {
            heap,
            atoms,
            shapes,
            swept: 0,
            realm: None,
        }
    }

    /// Drops the atoms nothing names any more, once a cycle pass has run since the last
    /// time. Whatever keeps an atom holds a [`Name`], so this is called where a new atom is
    /// about to be made.
    fn sweep_after_pass(&mut self) {
        if self.swept != self.heap.passes() {
            self.swept = self.heap.passes();
            self.atoms.sweep();
        }
    }

    /// Frees what only cycles keep alive, the shapes no object has and the atoms nothing
    /// names, until nothing more goes: a shape that goes may be the last to hold its
    /// prototype, which has a shape too.
    pub fn collect(&mut self) {
        loop {
            let before = self.heap.accounted();
            self.heap.collect();
            self.shapes.sweep(&mut self.heap);
            self.sweep_after_pass();
            if self.heap.accounted() == before {
                break;
            }
        }
    }

    /// The name of the property key `string`.
    pub fn intern(&mut self, string: &JsString) -> Name {
        self.sweep_after_pass();
        self.atoms.intern(string)
    }

    /// The name of the property key `text`.
    pub fn name(&mut self, text: &str) -> Name {
        let string = JsString::from_str(&mut self.heap, text);
        self.intern(&string)
    }

    /// A new symbol.
    pub fn new_symbol(&mut self, description: Option<&str>) -> Symbol {
        self.sweep_after_pass();
        let description = description.map(|text| JsString::from_str(&mut self.heap, text));
        self.atoms.symbol(&mut self.heap, description)
    }
}

impl Default for Runtime {
    fn default() -> Runtime {
        Runtime::new()
    }
}
