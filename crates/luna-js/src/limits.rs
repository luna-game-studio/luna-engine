//! The limits a runtime runs under, set by its embedder: fuel, a cap on the accounted size
//! of its cells, and a stack counted in slots and in native re-entries. Each is counted the
//! same natively and in wasm32, so a script meets it at the same point on every target.
//!
//! Out of fuel, out of memory and [`Terminator::stop`] end the running code without running
//! its `catch` or `finally` blocks and come back as an [`Exception`](crate::Exception) whose
//! `terminated` says why; the stack overflows with a `RangeError` a `catch` takes.

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// What a runtime may use.
#[derive(Clone, Debug)]
pub struct Limits {
    /// How much work it may do.
    pub fuel: Fuel,
    /// The accounted size its cells may reach, in bytes; no cap when `None`.
    pub memory: Option<u64>,
    /// How many slots its value stack may have: the registers of every frame, and
    /// [`REENTRY_SLOTS`] for each call from native code back into JavaScript.
    pub stack_slots: u32,
}

impl Default for Limits {
    /// No bound on fuel or memory, and a stack of 256 Ki slots.
    fn default() -> Limits {
        Limits {
            fuel: Fuel::Unlimited,
            memory: None,
            stack_slots: STACK_SLOTS,
        }
    }
}

/// Where a runtime's fuel comes from.
#[derive(Clone, Debug)]
pub enum Fuel {
    /// No bound.
    Unlimited,
    /// This many units, until [`Runtime::refuel`](crate::Runtime::refuel) gives more.
    Units(u64),
    /// A pool shared with other runtimes, drawn from in batches of [`BATCH`] units.
    Pool(Arc<FuelPool>),
}

/// Fuel that runtimes on any thread draw from, [`BATCH`] units at a time: together they do
/// no more work than it holds, and each stops with at most one batch of it unused.
#[derive(Debug, Default)]
pub struct FuelPool {
    units: AtomicU64,
}

/// How many units a runtime takes from a [`FuelPool`] at a time.
pub const BATCH: u64 = 10_000;

impl FuelPool {
    /// A pool of `units`.
    pub fn new(units: u64) -> Arc<FuelPool> {
        Arc::new(FuelPool {
            units: AtomicU64::new(units),
        })
    }

    /// The units no runtime has drawn yet.
    pub fn remaining(&self) -> u64 {
        self.units.load(Ordering::Relaxed)
    }

    /// Sets the units the pool holds.
    pub fn refill(&self, units: u64) {
        self.units.store(units, Ordering::Relaxed);
    }

    /// Puts back units a runtime drew and did not use.
    pub(crate) fn give_back(&self, units: u64) {
        self.units.fetch_add(units, Ordering::Relaxed);
    }

    /// Takes up to `wanted` units: fewer when the pool holds fewer, none when it is empty.
    pub(crate) fn draw(&self, wanted: u64) -> u64 {
        let mut held = self.units.load(Ordering::Relaxed);
        loop {
            let drawn = held.min(wanted);
            match self.units.compare_exchange_weak(
                held,
                held - drawn,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return drawn,
                Err(now) => held = now,
            }
        }
    }
}

/// Why a call ended without a value or an exception a script could catch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Terminated {
    /// The fuel ran out.
    Fuel,
    /// The accounted size would have passed the cap, also after a cycle pass.
    Memory,
    /// [`Terminator::stop`] was called.
    Stopped,
}

/// Stops a runtime from another thread: the running call ends at its next charge of fuel
/// with [`Terminated::Stopped`], or at once when it is blocked in `Atomics.wait`. A stop
/// asked for while nothing runs ends the next call.
#[derive(Clone, Debug, Default)]
pub struct Terminator(pub(crate) Arc<AtomicBool>);

impl Terminator {
    /// Asks the runtime to stop.
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
        crate::builtins::atomics::wake_stopped(&self.0);
    }
}

/// The default size of the value stack, in slots: 2 MiB accounted.
pub const STACK_SLOTS: u32 = 256 * 1024;

/// How many calls from native code back into JavaScript may be open at once: each one runs
/// the interpreter's loop again on the Rust stack.
pub const MAX_REENTRIES: u32 = 256;

/// The slots of the value stack each open re-entry takes.
pub const REENTRY_SLOTS: u32 = 256;

/// The Rust stack a thread needs to run a runtime at its default limits: its deepest
/// compile (1.0 MiB measured on x86-64) and [`MAX_REENTRIES`] re-entries (2 KiB each at
/// most), with room to spare. It fits the 2 MiB of Rust's spawned threads and of rayon's.
pub const NATIVE_STACK: usize = 1792 << 10;

/// How many frames an error's `stack` names: the innermost.
pub const STACK_FRAMES: usize = 64;

/// The most characters of a function's name an error's `stack` keeps; a longer name is cut
/// there and ends in `...`.
pub const STACK_NAME_LENGTH: usize = 256;

/// How many arguments a call may pass, a bound function's included: official QuickJS's
/// bound, which a program meets through `apply` or `bind`.
pub const MAX_ARGUMENTS: usize = 65_535;

/// The most code units a string may have, official QuickJS's bound: 2^30 - 1.
pub const MAX_STRING_LENGTH: usize = (1 << 30) - 1;

/// How many cells a cycle pass walks for a unit of fuel.
pub const CELLS_PER_UNIT: u64 = 16;

/// How many bytes copied a unit of fuel pays for.
pub const BYTES_PER_UNIT: u64 = 64;

/// How many slots of a generator's or an async function's frame moved out of the stack or
/// back a unit of fuel pays for.
pub const SLOTS_PER_UNIT: u64 = 64;

/// The limb operations of the big numbers writing a Number takes that a unit of fuel pays
/// for: a unit takes about as long as one of a loop's.
pub const LIMB_OPS_PER_UNIT: u64 = 128;

/// A work whose time grows with what a script gives it, and what it is charged.
#[derive(Clone, Copy, Debug)]
pub struct Charge {
    /// The work.
    pub work: &'static str,
    /// A unit of fuel for each of what.
    pub per: &'static str,
}

/// The table of charges: every work whose time a script controls pays a unit of fuel for
/// each step of it.
pub const CHARGES: [Charge; 33] = [
    Charge {
        work: "a loop's back-edge",
        per: "time round the loop",
    },
    Charge {
        work: "a call",
        per: "call, from bytecode or from native code",
    },
    Charge {
        work: "compiling",
        per: "byte of the source",
    },
    Charge {
        work: "a concatenation",
        per: "64 bytes of the string made",
    },
    Charge {
        work: "Array.prototype.join",
        per: "element, and 64 bytes of the string made",
    },
    Charge {
        work: "CreateListFromArrayLike",
        per: "element (Function.prototype.apply, and until iteration Object.fromEntries and AggregateError)",
    },
    Charge {
        work: "a bound function's call",
        per: "argument the function was bound with",
    },
    Charge {
        work: "a list of own keys",
        per: "key (Object.keys and its kin, assign, defineProperties, create, freeze and seal, for-in)",
    },
    Charge {
        work: "ToNumber of a string",
        per: "code unit",
    },
    Charge {
        work: "parseInt and parseFloat",
        per: "code unit",
    },
    Charge {
        work: "Function.prototype.toString",
        per: "64 bytes of the source",
    },
    Charge {
        work: "a property key's lookup",
        per: "probe of the table of names or of shapes past the fourth",
    },
    Charge {
        work: "a step of an iterator",
        per: "value (for-of, spread, array destructuring, yield*)",
    },
    Charge {
        work: "CopyDataProperties",
        per: "own key of the source (object spread and rest properties)",
    },
    Charge {
        work: "Promise.all, allSettled, any and race",
        per: "value of the iterable, as a step of an iterator",
    },
    Charge {
        work: "a walk along a prototype chain",
        per: "object stepped to (a lookup, in, an assignment, for-in, instanceof, isPrototypeOf, setPrototypeOf)",
    },
    Charge {
        work: "a walk along a chain of bound functions",
        per: "bound function of the chain (a call, new and instanceof)",
    },
    Charge {
        work: "a Number's digits",
        per: "128 limb operations of the big numbers writing a Number takes, and 64 characters toString with a radix, toFixed, toExponential and toPrecision write",
    },
    Charge {
        work: "BigInt arithmetic and conversions",
        per: "128 limb operations (the product of the operands' limbs for *, / and %, the square of the result's for **, half the limbs times the chunks of digits for converting to and from text, the limbs for comparing and copying)",
    },
    Charge {
        work: "String's methods, the URI functions, escape and unescape",
        per: "64 bytes of the string made, and 64 code units searched, compared or read",
    },
    Charge {
        work: "JSON.parse and JSON.stringify",
        per: "64 code units of the text read, 64 bytes of the text written, and member written",
    },
    Charge {
        work: "a regular expression's compile",
        per: "code unit of the pattern, range a set of it gains, and character of a class's strings",
    },
    Charge {
        work: "a regular expression's match",
        per: "group at each exec, instruction run, and character or group one instruction compares",
    },
    Charge {
        work: "String.prototype.replace and RegExp.prototype[Symbol.replace]",
        per: "match, capture read, 64 code units of the template read, and 64 bytes of the result as each piece is appended",
    },
    Charge {
        work: "String.prototype.split and RegExp.prototype[Symbol.split]",
        per: "position tried, part made, and capture read",
    },
    Charge {
        work: "case conversion and normalization",
        per: "code unit read, and written beyond those (toLowerCase, toUpperCase and their locale forms, normalize)",
    },
    Charge {
        work: "Intl and the locale methods of String, Number and BigInt",
        per: "part formatted, 64 digits formatted, 16 code units compared or segmented, locale or value of a list, and 64 units for the data a constructor loads",
    },
    Charge {
        work: "Array's methods",
        per: "element read, written, moved, deleted or skipped as a hole, and comparison of a sort",
    },
    Charge {
        work: "the methods of Map and Set, and groupBy",
        per: "entry visited, copied or grouped",
    },
    Charge {
        work: "a proxy's traps",
        per: "trap called, as a call, and key of an ownKeys trap's result checked",
    },
    Charge {
        work: "ArrayBuffer, SharedArrayBuffer and DataView",
        per: "64 bytes allocated, zeroed or copied (a new buffer, resize, slice, transfer)",
    },
    Charge {
        work: "typed arrays' methods",
        per: "element read, written, converted or compared (a comparison of a sort), and 64 bytes copied or filled",
    },
    Charge {
        work: "Atomics.notify",
        per: "waiter woken",
    },
];
