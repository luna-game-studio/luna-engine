//! A runtime: one heap with its atoms and shapes, and the realms that run in it.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::atom::{AtomTable, Name, Symbol};
use crate::bytecode::Code;
use crate::compile::compile;
use crate::front::Goal;
use crate::heap::{Heap, Ref, Value};
use crate::interp::Frame;
use crate::object::Completion;
use crate::realm::Realm;
use crate::shape::{AtomMap, Shapes};
use crate::string::JsString;

/// A place in a source.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Position {
    /// The source's name.
    pub source: String,
    /// The line, counted from 1.
    pub line: u32,
    /// The column in UTF-16 code units, counted from 1.
    pub column: u32,
}

/// A value that was thrown and not caught yet.
#[derive(Debug)]
pub struct Exception {
    /// What was thrown.
    pub value: Value,
    /// Where it was thrown: the instruction that threw it, or the place a source stops
    /// being a program. `None` for what native code throws outside any script.
    pub at: Option<Box<Position>>,
    /// Whether a `catch` may take it. What ends a run that passed its step limit is not.
    pub(crate) catchable: bool,
}

impl Exception {
    /// `value`, thrown.
    pub fn new(value: Value) -> Exception {
        let (at, catchable) = (None, true);
        Exception {
            value,
            at,
            catchable,
        }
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
    /// The registers of every frame, the running one's last.
    pub(crate) stack: Vec<Value>,
    pub(crate) frames: Vec<Frame>,
    /// How many calls from native code into JavaScript are open.
    pub(crate) reentries: u32,
    /// The value and the position of the exception a handler took last: a `finally` block
    /// that throws the value on keeps the position.
    pub(crate) caught: Option<(u64, Box<Position>)>,
    /// How many loop iterations and calls may still run; no bound when `None`.
    pub(crate) steps: Option<u64>,
    /// Where the running frame goes on after the instruction it is in.
    pub(crate) pc: usize,
    /// The symbols `Symbol.for` made, by their keys, and the key of each by its atom.
    pub(crate) symbol_registry: (HashMap<JsString, Symbol>, AtomMap<JsString>),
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
            stack: Vec::new(),
            frames: Vec::new(),
            reentries: 0,
            caught: None,
            steps: None,
            pc: 0,
            symbol_registry: Default::default(),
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

    /// Bounds how many loop iterations and calls the runtime may run from now on. Past the
    /// bound the running script ends with an error no `catch` takes.
    // shortcut: what a test run needs to end a script that loops for ever; the embedder's
    // fuel replaces it.
    pub fn set_step_limit(&mut self, steps: Option<u64>) {
        self.steps = steps;
    }

    /// Counts one loop iteration or call against the step limit.
    pub(crate) fn step_taken(&mut self) -> Result<(), Exception> {
        match &mut self.steps {
            Some(0) => {
                let mut stopped = self.range_error("the step limit was reached");
                stopped.catchable = false;
                Err(stopped)
            }
            Some(steps) => {
                *steps -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Compiles `text`, the source called `name`, without running it. A source that is not
    /// a program throws a `SyntaxError` whose position is where it stops being one.
    pub fn compile(&mut self, name: &str, text: &str, goal: Goal) -> Result<Ref<Code>, Exception> {
        compile(self, name, text, goal).map_err(|(error, source)| {
            let (line, column) = source.position(error.offset);
            let mut exception = self.syntax_error(&error.message);
            let source = name.to_string();
            exception.at = Some(Box::new(Position {
                source,
                line,
                column,
            }));
            exception
        })
    }

    /// Runs `text`, the source called `name`, as a script of the current realm.
    pub fn eval(&mut self, name: &str, text: &str) -> Completion {
        let code = self.compile(name, text, Goal::Script)?;
        self.declare_globals(&code.globals)?;
        let this = self.global().into();
        let frame = Frame {
            code: code.clone(),
            function: Value::UNDEFINED,
            this,
            new_target: Value::UNDEFINED,
            base: 0,
            pc: 0,
            result: 0,
            argc: 0,
            construct: false,
            caller_realm: self.realm.clone(),
        };
        self.push_frame(code, frame, 0)?;
        self.run()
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
        let description = description.map(|text| JsString::from_str(&mut self.heap, text));
        self.symbol(description)
    }

    /// A new symbol with the description given.
    pub(crate) fn symbol(&mut self, description: Option<JsString>) -> Symbol {
        self.sweep_after_pass();
        self.atoms.symbol(&mut self.heap, description)
    }
}

impl Default for Runtime {
    fn default() -> Runtime {
        Runtime::new()
    }
}
