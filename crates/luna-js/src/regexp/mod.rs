//! Regular expressions, modeled on QuickJS's `libregexp`: a parser of ECMAScript 2025's
//! pattern syntax and a compiler to a program of instructions ([`Program::compile`]), and a
//! backtracking matcher over the program ([`Program::exec`]) that keeps its own stack,
//! charges fuel for its work and bounds its memory.
//!
//! Patterns and inputs are UTF-16 code units; positions are indices of code units.

#![forbid(unsafe_code)]

mod compile;
mod exec;
mod parse;
mod program;

use std::fmt;

pub use exec::{Budget, Input, Match, Stop};
use parse::Failure;
pub use program::Program;

/// The flags of a regular expression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags(u8);

impl Flags {
    /// `d`: a match records the indices of its captures.
    pub const HAS_INDICES: Flags = Flags(1);
    /// `g`: a match starts where the last one ended.
    pub const GLOBAL: Flags = Flags(1 << 1);
    /// `i`: case is ignored.
    pub const IGNORE_CASE: Flags = Flags(1 << 2);
    /// `m`: `^` and `$` hold at the lines' ends too.
    pub const MULTILINE: Flags = Flags(1 << 3);
    /// `s`: `.` matches line terminators too.
    pub const DOT_ALL: Flags = Flags(1 << 4);
    /// `u`: the pattern and the input are code points.
    pub const UNICODE: Flags = Flags(1 << 5);
    /// `v`: as `u`, with set operations and strings in classes.
    pub const UNICODE_SETS: Flags = Flags(1 << 6);
    /// `y`: a match starts exactly where the last one ended.
    pub const STICKY: Flags = Flags(1 << 7);

    /// Each flag with its letter, in the order the `flags` of a regular expression lists
    /// them.
    const LETTERS: [(char, Flags); 8] = [
        ('d', Flags::HAS_INDICES),
        ('g', Flags::GLOBAL),
        ('i', Flags::IGNORE_CASE),
        ('m', Flags::MULTILINE),
        ('s', Flags::DOT_ALL),
        ('u', Flags::UNICODE),
        ('v', Flags::UNICODE_SETS),
        ('y', Flags::STICKY),
    ];

    /// The flags `text` spells. A code unit that is no flag, a flag given twice, or `u` with
    /// `v` is an error at that code unit.
    pub fn parse(text: &[u16]) -> Result<Flags, Error> {
        let mut flags = Flags::default();
        for (position, unit) in text.iter().enumerate() {
            let found = Flags::LETTERS
                .iter()
                .find(|(letter, _)| *letter as u16 == *unit);
            let Some(&(_, flag)) = found else {
                return Err(Error {
                    message: "unknown regular expression flag",
                    position,
                });
            };
            if flags.contains(flag) {
                return Err(Error {
                    message: "regular expression flag given twice",
                    position,
                });
            }
            flags = flags | flag;
            if flags.contains(Flags::UNICODE | Flags::UNICODE_SETS) {
                let message = "regular expression flags u and v cannot be used together";
                return Err(Error { message, position });
            }
        }
        Ok(flags)
    }

    /// Whether every flag of `other` is set.
    pub fn contains(self, other: Flags) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for Flags {
    type Output = Flags;

    fn bitor(self, other: Flags) -> Flags {
        Flags(self.0 | other.0)
    }
}

impl fmt::Display for Flags {
    /// The flags' letters in the order `dgimsuvy`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut set = Flags::LETTERS
            .iter()
            .filter(|(_, flag)| self.contains(*flag));
        set.try_for_each(|(letter, _)| write!(f, "{letter}"))
    }
}

/// Why a pattern or its flags are not a regular expression: what a script sees as an early
/// `SyntaxError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    /// What is wrong.
    pub message: &'static str,
    /// The code unit of the pattern, or of the flags, where it is wrong.
    pub position: usize,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {}", self.message, self.position)
    }
}

impl std::error::Error for Error {}

impl Program {
    /// Compiles `pattern` with `flags` within `budget`: the program, or why the pattern is
    /// none. It takes a unit of fuel for each code unit of the pattern, and the program's
    /// accounted size may not pass the budget's memory, which is checked as the program
    /// grows.
    pub fn compile(
        pattern: &[u16],
        flags: Flags,
        budget: &mut Budget,
    ) -> Result<Result<Program, Error>, Stop> {
        // The memory is a bound the caller keeps: the program is the caller's to count.
        let mut left = *budget;
        let compiled = Program::compile_within(pattern, flags, &mut left);
        budget.fuel = left.fuel;
        match compiled {
            Ok(program) => Ok(Ok(program)),
            Err(Failure::Syntax(error)) => Ok(Err(error)),
            Err(Failure::Stop(stop)) => Err(stop),
        }
    }

    fn compile_within(
        pattern: &[u16],
        flags: Flags,
        left: &mut Budget,
    ) -> Result<Program, Failure> {
        left.charge(pattern.len() as u64)?;
        let parsed = parse::parse(pattern, flags, left)?;
        Ok(compile::compile(parsed, flags, left)?)
    }
}
