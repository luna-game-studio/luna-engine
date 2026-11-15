//! A compiled regular expression: the instructions the matcher runs, modeled on the bytecode
//! of QuickJS's `libregexp`, and their listing.

use std::fmt;

use super::Flags;

/// The count a loop without an upper bound starts from: more iterations than a string has
/// code units.
pub(super) const UNBOUNDED: u32 = i32::MAX as u32;

/// One instruction. Places in the program are indices of instructions; `group` numbers a
/// capture group and `register` one of the program's registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Inst {
    /// Matches one character: the one read, or what it canonicalizes to when case is
    /// ignored.
    Char { code: u32, ignore_case: bool },
    /// Matches one character in the set at `set` of the program's sets.
    Set { set: u32, ignore_case: bool },
    /// Matches any character.
    Any,
    /// Matches any character but a line terminator.
    Dot,
    /// Steps back one character, failing at the start: around a character to match it
    /// backwards.
    Prev,
    /// Holds at the start of the input, and with `multiline` after a line terminator.
    LineStart { multiline: bool },
    /// Holds at the end of the input, and with `multiline` before a line terminator.
    LineEnd { multiline: bool },
    /// Holds between a word character and what is not one, or with `negate` anywhere else.
    /// With `ignore_case` the two letters that fold to word characters are word characters.
    WordBoundary { negate: bool, ignore_case: bool },
    /// Continues at `target`.
    Goto { target: u32 },
    /// Tries one way and keeps the other for backtracking: `target` first when `goto_first`,
    /// the next instruction first otherwise.
    Split { target: u32, goto_first: bool },
    /// Records the position as a group's start, or its end.
    Save { group: u32, end: bool },
    /// Makes the groups from `first` to `last` undefined.
    SaveReset { first: u32, last: u32 },
    /// Matches what the first defined group of the list at `list` matched, forwards or
    /// backwards; an undefined group matches the empty string.
    BackReference {
        list: u32,
        backward: bool,
        ignore_case: bool,
    },
    /// Runs the instructions up to its `LookMatch` at this position without consuming, then
    /// continues at `target`: when they match, or with `negate` when they do not.
    Look { target: u32, negate: bool },
    /// Ends a `Look`'s instructions.
    LookMatch { negate: bool },
    /// Sets a register to a loop's count.
    SetCount { register: u16, count: u32 },
    /// Sets a register to the position.
    SetPosition { register: u16 },
    /// Fails when the position is still the one in the register: an iteration that could
    /// match nothing matched nothing.
    CheckAdvance { register: u16 },
    /// Counts the register down and continues at `target` until it is zero.
    Loop { register: u16, target: u32 },
    /// Counts the register down. Above `limit` an iteration is owed and the loop continues
    /// at `target`. At or below it the loop may go on or stop, `target` first when `greedy`,
    /// and stops at zero; with `check_advance` an iteration that was not owed and left the
    /// position where register `register + 1` recorded it fails.
    LoopSplit {
        register: u16,
        limit: u32,
        target: u32,
        greedy: bool,
        check_advance: bool,
    },
    /// The whole pattern matched.
    Match,
}

/// A compiled regular expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub(super) flags: Flags,
    pub(super) insts: Vec<Inst>,
    /// The sets `Inst::Set` names: ranges in order, both ends inside.
    pub(super) sets: Vec<Box<[(u32, u32)]>>,
    /// The lists of groups `Inst::BackReference` names.
    pub(super) lists: Vec<Box<[u32]>>,
    /// The name of each group, the whole match first.
    pub(super) names: Vec<Option<Box<str>>>,
    pub(super) registers: u16,
}

impl Program {
    /// The flags the pattern was compiled with.
    pub fn flags(&self) -> Flags {
        self.flags
    }

    /// How many captures a match has: the whole match and each group.
    pub fn capture_count(&self) -> usize {
        self.names.len()
    }

    /// The name of each capture, at its number: `None` for the whole match and for a group
    /// without a name. Groups in different alternatives may share a name.
    pub fn group_names(&self) -> &[Option<Box<str>>] {
        &self.names
    }

    /// The accounted size of the program: what a regular expression object holds beyond its
    /// own cell, the same on every target.
    pub fn accounted_size(&self) -> u64 {
        let sets: usize = self.sets.iter().map(|set| 16 + 8 * set.len()).sum();
        let lists: usize = self.lists.iter().map(|list| 16 + 4 * list.len()).sum();
        let names: usize = self
            .names
            .iter()
            .map(|name| 16 + name.as_ref().map_or(0, |name| name.len()))
            .sum();
        (16 * self.insts.len() + sets + lists + names) as u64
    }
}

/// A character as a listing shows it.
struct Shown(u32);

impl fmt::Display for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match char::from_u32(self.0) {
            Some(character) if character.is_ascii_graphic() => write!(f, "'{character}'"),
            _ => write!(f, "U+{:04X}", self.0),
        }
    }
}

impl fmt::Display for Program {
    /// The program's listing: its flags, counts and group names, then an instruction a line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "flags \"{}\", captures {}, registers {}",
            self.flags,
            self.names.len(),
            self.registers
        )?;
        for (group, name) in self.names.iter().enumerate() {
            if let Some(name) = name {
                writeln!(f, "group {group} <{name}>")?;
            }
        }
        let case = |ignore_case: &bool| if *ignore_case { "_i" } else { "" };
        for (at, inst) in self.insts.iter().enumerate() {
            write!(f, "{at:4}: ")?;
            match inst {
                Inst::Char { code, ignore_case } => {
                    write!(f, "char{} {}", case(ignore_case), Shown(*code))
                }
                Inst::Set { set, ignore_case } => {
                    write!(f, "set{}", case(ignore_case))?;
                    for &(first, last) in &self.sets[*set as usize] {
                        match first == last {
                            true => write!(f, " {}", Shown(first))?,
                            false => write!(f, " {}-{}", Shown(first), Shown(last))?,
                        }
                    }
                    Ok(())
                }
                Inst::Any => write!(f, "any"),
                Inst::Dot => write!(f, "dot"),
                Inst::Prev => write!(f, "prev"),
                Inst::LineStart { multiline } => {
                    write!(f, "line_start{}", if *multiline { "_m" } else { "" })
                }
                Inst::LineEnd { multiline } => {
                    write!(f, "line_end{}", if *multiline { "_m" } else { "" })
                }
                Inst::WordBoundary {
                    negate,
                    ignore_case,
                } => {
                    write!(
                        f,
                        "{}word_boundary{}",
                        if *negate { "not_" } else { "" },
                        case(ignore_case)
                    )
                }
                Inst::Goto { target } => write!(f, "goto {target}"),
                Inst::Split {
                    target,
                    goto_first: true,
                } => write!(f, "split_goto_first {target}"),
                Inst::Split {
                    target,
                    goto_first: false,
                } => write!(f, "split_next_first {target}"),
                Inst::Save { group, end: false } => write!(f, "save_start {group}"),
                Inst::Save { group, end: true } => write!(f, "save_end {group}"),
                Inst::SaveReset { first, last } => write!(f, "save_reset {first} {last}"),
                Inst::BackReference {
                    list,
                    backward,
                    ignore_case,
                } => {
                    let backward = if *backward { "backward_" } else { "" };
                    write!(f, "{backward}back_reference{}", case(ignore_case))?;
                    self.lists[*list as usize]
                        .iter()
                        .try_for_each(|group| write!(f, " {group}"))
                }
                Inst::Look { target, negate } => {
                    write!(
                        f,
                        "{}lookahead {target}",
                        if *negate { "negative_" } else { "" }
                    )
                }
                Inst::LookMatch { negate } => {
                    write!(
                        f,
                        "{}lookahead_match",
                        if *negate { "negative_" } else { "" }
                    )
                }
                Inst::SetCount {
                    register,
                    count: UNBOUNDED,
                } => write!(f, "set_count r{register} unbounded"),
                Inst::SetCount { register, count } => write!(f, "set_count r{register} {count}"),
                Inst::SetPosition { register } => write!(f, "set_position r{register}"),
                Inst::CheckAdvance { register } => write!(f, "check_advance r{register}"),
                Inst::Loop { register, target } => write!(f, "loop r{register} {target}"),
                Inst::LoopSplit {
                    register,
                    limit,
                    target,
                    greedy,
                    check_advance,
                } => {
                    let check = if *check_advance { "check_advance_" } else { "" };
                    let first = if *greedy { "goto" } else { "next" };
                    write!(
                        f,
                        "loop_{check}split_{first}_first r{register} limit {limit} {target}"
                    )
                }
                Inst::Match => write!(f, "match"),
            }?;
            writeln!(f)?;
        }
        Ok(())
    }
}
