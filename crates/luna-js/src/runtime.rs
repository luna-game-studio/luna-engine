//! A runtime: one heap with its atoms and shapes, and the realms that run in it.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::atom::{AtomTable, Name, Symbol};
use crate::bytecode::Code;
use crate::compile::compile;
use crate::embed::{Host, NoHost};
use crate::front::Goal;
use crate::heap::{Accounted, Heap, Kind, Nothing, Ref, Trace, Tracer, Value};
use crate::interp::Frame;
use crate::limits::{BATCH, Fuel, FuelPool, Limits, Terminated, Terminator};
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
    /// Why the call ended without an exception a script may catch, when it did: no `catch`
    /// or `finally` block ran, and `value` is `undefined`.
    pub terminated: Option<Terminated>,
    /// Whether it is the `SyntaxError` for syntax the engine does not compile yet, which
    /// says nothing about the source.
    pub(crate) unsupported: bool,
}

impl Exception {
    /// `value`, thrown.
    pub fn new(value: Value) -> Exception {
        let (at, terminated, unsupported) = (None, None, false);
        Exception {
            value,
            at,
            terminated,
            unsupported,
        }
    }

    /// The end of a call that ran out of what `why` names.
    pub(crate) fn terminated(why: Terminated) -> Exception {
        let (value, at, terminated, unsupported) = (Value::UNDEFINED, None, Some(why), false);
        Exception {
            value,
            at,
            terminated,
            unsupported,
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
    /// Whether native code is running: a call it makes takes the Rust stack a re-entry does.
    pub(crate) in_native: bool,
    /// The value and the position of the exception a handler took last: a `finally` block
    /// that throws the value on keeps the position.
    pub(crate) caught: Option<(u64, Box<Position>)>,
    /// The fuel this runtime holds; drawn from `pool` when there is one.
    fuel: u64,
    pool: Option<Arc<FuelPool>>,
    /// The units used.
    used: u64,
    /// Units of work done where it could not fail, charged with the next charge.
    pub(crate) owed: u64,
    /// Whether something the running call needed found no room under the cap where it
    /// could not fail: the next charge ends the call.
    pub(crate) out_of_room: bool,
    /// Whether charges count: not while a realm's intrinsics are made.
    pub(crate) charging: bool,
    stop: Terminator,
    /// How many slots the value stack may have.
    pub(crate) stack_slots: usize,
    /// Where the running frame goes on after the instruction it is in.
    pub(crate) pc: usize,
    /// The symbols `Symbol.for` made, by their keys, and the key of each by its atom.
    pub(crate) symbol_registry: (HashMap<JsString, Symbol>, AtomMap<JsString>),
    /// The property keys the engine reads often, by their text.
    pub(crate) words: Vec<(&'static str, Name)>,
    /// The jobs waiting, and the host's hooks for them.
    pub(crate) jobs: crate::job::Jobs,
    /// Whether `Atomics.wait` may block, and the pending `Atomics.waitAsync` promises.
    pub(crate) waits: crate::builtins::atomics::Waits,
    /// What the embedder answers: the clock and the time zone.
    pub(crate) host: Box<dyn Host>,
    /// The objects that hold each cell held weakly, by the cell's id: told when it dies.
    pub(crate) weak_holders: HashMap<usize, crate::builtins::weak::Holders>,
    /// The room the holders take under the cap.
    pub(crate) holder_room: crate::builtins::weak::HolderRoom,
    /// What `WeakRef`s made or read in the current job keep alive until it ends.
    pub(crate) kept: crate::builtins::weak_ref::Kept,
    /// The modules loaded.
    pub(crate) modules: crate::module::Modules,
    /// What the first context is a copy of.
    pub(crate) template: Option<Arc<crate::embed::Template>>,
    /// The values the embedder keeps with the runtime: in a template's copy, the copies of
    /// those its prelude kept.
    pub(crate) held: Vec<Value>,
    /// The `RangeError` of the stack's last overflow, which a script may catch but not make.
    pub(crate) overflow: Option<Value>,
    /// The data Intl's constructors read.
    #[cfg(feature = "intl")]
    pub(crate) intl_data: Arc<crate::intl::Data>,
}

/// `message` with each word longer than 64 characters cut to its first 64, as a name in a
/// message is: the source's names the parser's messages quote can be any length.
fn shortened(message: &str) -> String {
    const SHOWN: usize = 64;
    let (mut shown, mut word) = (String::with_capacity(message.len().min(1024)), 0);
    for c in message.chars() {
        let ends = c.is_whitespace() || matches!(c, '`' | '\'' | '"');
        word = if ends { 0 } else { word + 1 };
        match word {
            n if n <= SHOWN => shown.push(c),
            n if n == SHOWN + 1 => shown.push_str("..."),
            _ => {}
        }
    }
    shown
}

/// The bytes of room a compile of a script's text takes for each byte: the syntax tree,
/// the analysis and the code being made, outside the heap until the compile ends. So a
/// text longer than a 320th of the room left under the cap is refused before it parses.
/// Measured (Intel Core i5-14490F): at most 268 bytes a byte of the process's peak, for an
/// array of arrow functions; 30 to 220 for other statements.
const COMPILE_ROOM: u64 = 320;

/// Room under the memory cap for a list native code builds outside the heap from what a
/// script gave it, counted in the accounted size for as long as it is held.
pub(crate) struct Room(u64);

impl Room {
    /// The bytes it holds.
    pub(crate) fn bytes(&self) -> u64 {
        self.0
    }

    /// The bytes counted for each value of a list.
    pub(crate) const VALUE: u64 = 8;
    /// The bytes counted for each property key of a list.
    pub(crate) const KEY: u64 = 16;
    /// The bytes counted for each property key and descriptor of a list.
    pub(crate) const DESCRIPTOR: u64 = 64;
}

impl Accounted for Room {
    const SIZE: u64 = 40;

    fn extra(&self) -> u64 {
        self.0
    }
}

impl Trace for Room {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}
}

impl Runtime {
    /// A runtime with no realm yet, and no bound on its fuel or memory.
    pub fn new() -> Runtime {
        Runtime::with_limits(Limits::default())
    }

    /// A runtime with no realm yet that runs within `limits`.
    pub fn with_limits(limits: Limits) -> Runtime {
        let mut heap = Heap::new();
        heap.set_cap(limits.memory);
        let atoms = AtomTable::new(&mut heap);
        let shapes = Shapes::new(&mut heap);
        let mut rt = Runtime {
            heap,
            atoms,
            shapes,
            swept: 0,
            realm: None,
            stack: Vec::new(),
            frames: Vec::new(),
            reentries: 0,
            in_native: false,
            caught: None,
            fuel: 0,
            pool: None,
            used: 0,
            owed: 0,
            charging: true,
            out_of_room: false,
            stop: Terminator::default(),
            stack_slots: limits.stack_slots as usize,
            pc: 0,
            symbol_registry: Default::default(),
            words: Vec::new(),
            jobs: Default::default(),
            waits: Default::default(),
            host: Box::new(NoHost),
            weak_holders: HashMap::new(),
            holder_room: Default::default(),
            kept: Default::default(),
            modules: Default::default(),
            template: None,
            held: Vec::new(),
            overflow: None,
            #[cfg(feature = "intl")]
            intl_data: Arc::new(crate::intl::Data::compiled()),
        };
        match limits.fuel {
            Fuel::Unlimited => rt.fuel = u64::MAX,
            Fuel::Units(units) => rt.fuel = units,
            Fuel::Pool(pool) => rt.pool = Some(pool),
        }
        rt
    }

    /// Gives the runtime its embedder's answers: the clock and the time zone.
    pub fn set_host(&mut self, host: Box<dyn Host>) {
        self.host = host;
    }

    /// Gives Intl the data its constructors read from now on; a runtime starts with the
    /// compiled data.
    #[cfg(feature = "intl")]
    pub fn set_intl_data(&mut self, data: Arc<crate::intl::Data>) {
        self.intl_data = data;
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
        self.forget_the_dead();
    }

    /// Gives the runtime `units` of fuel in place of what it has left, or, when it draws
    /// from a pool, that many before it draws again.
    pub fn refuel(&mut self, units: u64) {
        self.fuel = units;
    }

    /// How many units of fuel the runtime used: all it was given, once it ran out.
    pub fn fuel_used(&self) -> u64 {
        self.used
    }

    /// What stops this runtime from another thread.
    pub fn terminator(&self) -> Terminator {
        self.stop.clone()
    }

    /// Charges `units` of fuel. Fails, ending the running call, when the fuel runs out, when
    /// the accounted size passed the cap, or when the runtime was asked to stop. An embedder
    /// charges with it the work its native functions do for a script.
    pub fn charge(&mut self, units: u64) -> Result<(), Exception> {
        if !self.charging {
            return Ok(());
        }
        if self.heap.has_died() {
            self.forget_the_dead();
        }
        let owed = std::mem::take(&mut self.owed) + self.atoms.take_excess();
        let units = units + owed + self.shapes.take_excess() + self.heap.take_walked();
        if self.stop.0.load(Ordering::Relaxed) {
            return Err(Exception::terminated(Terminated::Stopped));
        }
        if self.out_of_room {
            return Err(Exception::terminated(Terminated::Memory));
        }
        if self.heap.over_cap() {
            self.heap.clear_over_cap();
            if !self.fits(0) {
                return Err(Exception::terminated(Terminated::Memory));
            }
        }
        self.fill(units);
        match self.fuel.checked_sub(units) {
            Some(left) => {
                self.fuel = left;
                self.used += units;
                Ok(())
            }
            None => {
                // What is left is too little for the work, and is used up by it.
                self.used += std::mem::take(&mut self.fuel);
                Err(Exception::terminated(Terminated::Fuel))
            }
        }
    }

    /// Draws from the pool, when the runtime has one, until it holds `units`.
    fn fill(&mut self, units: u64) {
        if self.fuel < units
            && let Some(pool) = &self.pool
        {
            while self.fuel < units {
                match pool.draw(BATCH.max(units - self.fuel)) {
                    0 => break,
                    drawn => self.fuel += drawn,
                }
            }
        }
    }

    /// Takes fuel for work that charges as it goes: at least `wanted` units, or all that is
    /// left when that is less, after the checks and debts of a charge. Fails when nothing is
    /// left; what is taken and not used goes back by [`Runtime::refund`].
    pub(crate) fn draw(&mut self, wanted: u64) -> Result<u64, Exception> {
        // A draw takes this many at least, so the checks run a draw in this many units; on a
        // pool a batch, so that other runtimes find the rest there.
        const DRAW: u64 = 1 << 16;
        self.charge(0)?;
        let least = match self.pool {
            Some(_) => BATCH,
            None => DRAW,
        };
        let taken = wanted.max(least);
        self.fill(taken);
        let taken = taken.min(self.fuel);
        self.fuel -= taken;
        self.used += taken;
        match taken {
            0 => Err(Exception::terminated(Terminated::Fuel)),
            taken => Ok(taken),
        }
    }

    /// Gives back fuel [`Runtime::draw`] took and the work did not use; on a pool what
    /// the runtime then holds beyond a batch goes back to it.
    pub(crate) fn refund(&mut self, units: u64) {
        self.fuel += units;
        self.used -= units;
        if let Some(pool) = &self.pool
            && self.fuel > BATCH
        {
            pool.give_back(self.fuel - BATCH);
            self.fuel = BATCH;
        }
    }

    /// What the outermost call into the runtime ends with: a stop is over once it ended a
    /// call, the cells a call that ran out of memory left in cycles are freed, and a cap
    /// passed during the call no longer counts.
    pub(crate) fn settle(&mut self, completion: Completion) -> Completion {
        if !self.frames.is_empty() {
            return completion;
        }
        // A call that ends past the cap ran out of memory; whether the next call has room is
        // decided at its first charge, by the size then.
        let completion = match completion {
            Ok(_) if self.heap.over_cap() && !self.fits(0) => {
                Err(Exception::terminated(Terminated::Memory))
            }
            completion => completion,
        };
        self.heap.clear_over_cap();
        self.out_of_room = false;
        if let Err(Exception {
            terminated: Some(why),
            ..
        }) = &completion
        {
            match why {
                Terminated::Stopped => self.stop.0.store(false, Ordering::Relaxed),
                Terminated::Memory => self.collect(),
                Terminated::Fuel => {}
            }
        }
        completion
    }

    /// Whether work is owed, or the heap passed its cap, since the last charge: the
    /// interpreter charges after any instruction that leaves it so.
    pub(crate) fn owes(&self) -> bool {
        self.owed != 0
            || self.out_of_room
            || self.atoms.owes()
            || self.shapes.owes()
            || self.heap.owes()
            || self.heap.has_died()
    }

    /// Forgets the work owed: what making a realm's intrinsics did.
    pub(crate) fn forgive(&mut self) {
        self.owed = 0;
        self.atoms.take_excess();
        self.shapes.take_excess();
        self.heap.take_walked();
    }

    /// Room for `bytes` under the memory cap, counted until the room is dropped; the call
    /// ends out of memory when there is none.
    pub(crate) fn room(&mut self, bytes: u64) -> Result<Ref<Room>, Exception> {
        if !self.fits(Room::SIZE + bytes) {
            return Err(Exception::terminated(Terminated::Memory));
        }
        Ok(self.heap.alloc(Room(bytes)))
    }

    /// Whether `size` more bytes fit under the memory cap, after freeing what only cycles
    /// keep alive and the shapes and names nothing uses when they do not fit before.
    pub(crate) fn fits(&mut self, size: u64) -> bool {
        if self.heap.within_cap(size) {
            return true;
        }
        self.collect();
        self.heap.within_cap(size)
    }

    /// Refuses a compile of `text` that would take more of the native stack than the host
    /// says is left, by how deep `text` nests: the `RangeError` of a stack overflow.
    fn compile_stack(&mut self, text: &str, goal: Goal) -> Result<(), Exception> {
        let Some(left) = self.host.stack_left() else {
            return Ok(());
        };
        if left >= crate::front::DEEPEST_COMPILE_STACK {
            return Ok(());
        }
        // A source nested past the bound is refused by the parse, with its position.
        let need = crate::front::compile_stack(text, goal).unwrap_or(0);
        match need > left {
            true => Err(self.stack_overflow()),
            false => Ok(()),
        }
    }

    /// Compiles `text`, the source called `name`, without running it. A source that is not
    /// a program throws a `SyntaxError` whose position is where it stops being one.
    pub fn compile(&mut self, name: &str, text: &str, goal: Goal) -> Result<Ref<Code>, Exception> {
        self.charge(text.len() as u64)?;
        self.compile_stack(text, goal)?;
        compile(self, name, text, goal)
            .map_err(|(error, source)| self.compile_error(name, error, &source))
    }

    /// Compiles `text`, the module called `name`: its body's code and its records' entries.
    pub(crate) fn compile_module(
        &mut self,
        name: &str,
        text: &str,
    ) -> Result<(Ref<Code>, crate::module::ModuleInfo), Exception> {
        self.charge(text.len() as u64)?;
        self.compile_stack(text, Goal::Module)?;
        crate::compile::compile_module(self, name, text)
            .map_err(|(error, source)| self.compile_error(name, error, &source))
    }

    /// Compiles `text`, the code of an eval, in the scope `scope` describes.
    pub(crate) fn compile_eval(
        &mut self,
        name: &str,
        text: &JsString,
        scope: &crate::bytecode::EvalScope,
        super_property: bool,
    ) -> Result<(Ref<Code>, Vec<u32>), Exception> {
        self.charge(text.len() as u64)?;
        if self.host.stack_left().is_some() {
            let units: Vec<u16> = text.units().collect();
            self.compile_stack(&String::from_utf16_lossy(&units), Goal::Script)?;
        }
        // A byte of the text the parser reads, a code unit's escape as much as the others.
        let _room = self.room(COMPILE_ROOM * crate::front::text_size(text.units()).0)?;
        crate::compile::compile_eval(self, name, text, scope, super_property)
            .map_err(|(error, source)| self.compile_error(name, error, &source))
    }

    /// Compiles `text`, the source of a function the constructor of functions made.
    pub(crate) fn compile_function(
        &mut self,
        text: crate::front::Text,
        kind: crate::bytecode::CodeKind,
        parts: (u32, u32, u32),
    ) -> Result<Ref<Code>, Exception> {
        self.charge(text.units)?;
        self.compile_stack(&text.text, Goal::Script)?;
        let _room = self.room(COMPILE_ROOM * text.text.len() as u64)?;
        crate::compile::compile_function(self, text, kind, parts)
            .map_err(|(error, source)| self.compile_error("anonymous", error, &source))
    }

    /// The exception of a compile that failed.
    fn compile_error(
        &mut self,
        name: &str,
        error: crate::front::SyntaxError,
        source: &crate::bytecode::Source,
    ) -> Exception {
        if let Some(why) = error.stopped {
            return Exception::terminated(why);
        }
        let (line, column) = source.position(error.offset);
        let mut exception = self.syntax_error(&shortened(&error.message));
        exception.unsupported = error.unsupported;
        let source = name.to_string();
        exception.at = Some(Box::new(Position {
            source,
            line,
            column,
        }));
        exception
    }

    /// Runs `text`, the source called `name`, as a script of the current realm.
    pub fn eval(&mut self, name: &str, text: &str) -> Completion {
        let completion = self.eval_script(name, text);
        self.settle(completion)
    }

    fn eval_script(&mut self, name: &str, text: &str) -> Completion {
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
            generator: Value::UNDEFINED,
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
