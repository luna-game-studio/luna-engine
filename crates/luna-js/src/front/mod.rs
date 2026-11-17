//! The front end: luna's parser reads a source with the runtime's room and fuel, nested no
//! deeper than the native stack the host has left holds, and its errors become the
//! engine's.

#![forbid(unsafe_code)]

use crate::heap::Ref;
use crate::limits::Terminated;
use crate::runtime::{Room, Runtime};
use crate::syntax::{self, Arena, Budget, Exhausted, Parsed};

pub use crate::syntax::{FUNCTION_UNITS, MAX_DEPTH};

/// The native stack a parse and compile take besides their nesting.
const COMPILE_BASE_STACK: usize = 64 << 10;
/// The most native stack a parse or a compile takes a unit of the tree's depth: a
/// pattern's groups 1,022 deep, the deepest compile, take 1,006 KiB on x86-64 in release
/// and 974 KiB in the dev profile.
const COMPILE_UNIT_STACK: usize = 1 << 10;
/// The native stack the deepest parse and compile, [`MAX_DEPTH`] units deep, may take.
pub const DEEPEST_COMPILE_STACK: usize =
    COMPILE_BASE_STACK + COMPILE_UNIT_STACK * MAX_DEPTH as usize;

/// How many units deep a source may nest with `left` bytes of native stack left: `None`
/// when the stack holds the deepest compile.
pub fn depth_for_stack(left: usize) -> Option<u32> {
    match left >= DEEPEST_COMPILE_STACK {
        true => None,
        false => Some((left.saturating_sub(COMPILE_BASE_STACK) / COMPILE_UNIT_STACK) as u32),
    }
}

/// What a source is parsed as.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal {
    /// A script.
    Script,
    /// A module: strict, with `import` and `export`.
    Module,
}

impl From<Goal> for syntax::Goal {
    fn from(goal: Goal) -> syntax::Goal {
        match goal {
            Goal::Script => syntax::Goal::Script,
            Goal::Module => syntax::Goal::Module,
        }
    }
}

/// Why a source is not a program: what a `SyntaxError` says; or why compiling it stopped
/// before the end.
#[derive(Debug)]
pub struct SyntaxError {
    /// What is wrong.
    pub message: String,
    /// The offset in the source where it is.
    pub offset: u32,
    /// Whether the source may well be a program, in syntax the engine does not compile
    /// yet: not an error of the source.
    pub unsupported: bool,
    /// The limit that stopped the compile, which is no error of the source.
    pub stopped: Option<Terminated>,
    /// Whether the source nests deeper than the native stack left holds: the `RangeError`
    /// of a stack overflow, no error of the source.
    pub overflow: bool,
}

impl SyntaxError {
    pub(crate) fn new(message: impl Into<String>, offset: u32) -> SyntaxError {
        SyntaxError {
            message: message.into(),
            offset,
            unsupported: false,
            stopped: None,
            overflow: false,
        }
    }

    /// The compile stopped at `offset` by the limit `why`.
    pub(crate) fn stopped(why: Terminated, offset: u32) -> SyntaxError {
        SyntaxError {
            stopped: Some(why),
            ..SyntaxError::new("the compile stopped at a limit", offset)
        }
    }

    /// What is refused because the engine does not compile `what` yet.
    pub(crate) fn unsupported(what: &str, offset: u32) -> SyntaxError {
        SyntaxError {
            unsupported: true,
            ..SyntaxError::new(format!("{what} not supported yet"), offset)
        }
    }
}

impl From<syntax::Error> for SyntaxError {
    fn from(error: syntax::Error) -> SyntaxError {
        match error {
            syntax::Error::Syntax(error) => SyntaxError::new(error.message, error.span.start),
            syntax::Error::Exhausted(Exhausted::Stack) => SyntaxError {
                overflow: true,
                ..SyntaxError::new("the source nests deeper than the stack left holds", 0)
            },
            syntax::Error::Exhausted(why) => SyntaxError::stopped(terminated(why), 0),
        }
    }
}

/// The limit of the engine that `why` is.
fn terminated(why: Exhausted) -> Terminated {
    match why {
        Exhausted::Fuel => Terminated::Fuel,
        Exhausted::Stopped => Terminated::Stopped,
        Exhausted::Memory | Exhausted::Stack => Terminated::Memory,
    }
}

/// The runtime's room and fuel, lent to a parse: each step of room its arena takes is held
/// for as long as the compile keeps the arena.
struct Lent<'r> {
    rt: &'r mut Runtime,
    rooms: Vec<Ref<Room>>,
}

impl Budget for Lent<'_> {
    fn take(&mut self, bytes: usize) -> Result<(), Exhausted> {
        let room = self.rt.room(bytes as u64).map_err(exhausted)?;
        self.rooms.push(room);
        Ok(())
    }

    fn charge(&mut self, units: u64) -> Result<(), Exhausted> {
        self.rt.charge(units).map_err(exhausted)
    }
}

/// The budget's end that a runtime's exception of a limit is.
fn exhausted(thrown: crate::Exception) -> Exhausted {
    match thrown.terminated {
        Some(Terminated::Fuel) => Exhausted::Fuel,
        Some(Terminated::Stopped) => Exhausted::Stopped,
        _ => Exhausted::Memory,
    }
}

/// A parse and the room its arena holds, which the compile keeps until it ends.
pub(crate) struct Read<'a> {
    pub parsed: Parsed<'a>,
    pub _rooms: Vec<Ref<Room>>,
}

/// Parses `source` as `goal` in `context`, into `arena`, with `rt`'s room and fuel, no
/// deeper than the native stack the host has left holds.
pub(crate) fn parse<'a>(
    rt: &mut Runtime,
    arena: &'a Arena,
    source: &'a syntax::Source<'_>,
    goal: syntax::Goal,
    context: syntax::Context<'_>,
) -> Result<Read<'a>, SyntaxError> {
    let max_depth = rt.host.stack_left().and_then(depth_for_stack);
    let context = syntax::Context {
        max_depth,
        ..context
    };
    let mut lent = Lent {
        rt,
        rooms: Vec::new(),
    };
    let parsed = syntax::parse(arena, source, goal, &context, &mut lent)?;
    Ok(Read {
        parsed,
        _rooms: lent.rooms,
    })
}
