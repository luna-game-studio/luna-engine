//! The matcher: QuickJS's backtracking executor over a program. It keeps its own stack, so
//! a pattern's nesting and a match's length cost none of the thread's; it charges fuel for
//! every group when it starts, for every instruction and for every character or group a
//! single instruction works through; and its stack's growth is counted against a memory
//! bound.

use super::Flags;
use super::program::{Inst, Program};
use crate::string::JsString;
use crate::unicode;

/// The string a regular expression is matched against, as it is stored.
#[derive(Clone, Copy, Debug)]
pub enum Input<'a> {
    /// A byte a code unit.
    Latin1(&'a [u8]),
    /// Two bytes a code unit.
    Utf16(&'a [u16]),
}

impl<'a> From<&'a JsString> for Input<'a> {
    fn from(string: &'a JsString) -> Input<'a> {
        match (string.as_latin1(), string.as_utf16()) {
            (Some(units), _) => Input::Latin1(units),
            (None, units) => Input::Utf16(units.unwrap_or(&[])),
        }
    }
}

impl Input<'_> {
    /// The length in code units.
    pub fn len(&self) -> usize {
        match self {
            Input::Latin1(units) => units.len(),
            Input::Utf16(units) => units.len(),
        }
    }

    /// Whether the string has no code unit.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// What one compile or one match may use. Both are counted the same on every target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// The fuel left. A compile takes what [`Program::compile`] says. A match takes a unit
    /// for each group of the program when it starts, the whole match among them, then a
    /// unit an instruction. An instruction that resets groups costs a unit for each of them
    /// in all; a back reference costs a unit for each group of its list it looks at in all,
    /// and one more for each character it compares.
    pub fuel: u64,
    /// The accounted bytes that may be held: a bound, which is not spent. A compile holds
    /// its program, as [`Program::accounted_size`] counts it. A match holds eight bytes for
    /// each end of a capture and each register of the program, and on its stack sixteen a
    /// saved alternative and eight a saved capture or counter; they are free again when the
    /// match ends. The stack is counted by its entries, not by what its vectors have
    /// reserved for them, which may be twice as much; the result of a match is the caller's
    /// and is not counted.
    pub memory: u64,
}

impl Budget {
    /// Counts `bytes` more against the memory, or fails when they pass it.
    pub(super) fn grow(&mut self, bytes: u64) -> Result<(), Stop> {
        self.memory = self.memory.checked_sub(bytes).ok_or(Stop::Memory)?;
        Ok(())
    }
}

/// Why a compile or a match ended without an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The fuel ran out.
    Fuel,
    /// The program or the matcher's stack would pass the memory bound.
    Memory,
}

/// A match: where each capture starts and ends, in code units; the whole match first.
/// `None` is a group that did not take part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub captures: Vec<Option<std::ops::Range<usize>>>,
}

/// A capture or register that holds nothing.
const NONE: u32 = u32::MAX;

/// The accounted sizes of the stack's entries.
const CHOICE_SIZE: u64 = 16;
const SAVED_SIZE: u64 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The other way of a split.
    Split,
    /// Where a lookaround started, to return to when what it holds matched.
    Look,
    /// The same for a negative lookaround, to return to when what it holds failed.
    NegativeLook,
}

/// A point to come back to: where to continue, at which position, and how much of the saved
/// values to put back first.
#[derive(Clone, Copy)]
struct Choice {
    pc: u32,
    position: u32,
    saved: u32,
    kind: Kind,
}

struct Matcher<'a, 'r> {
    program: &'a Program,
    input: Input<'a>,
    /// Whether characters are code points: Unicode mode, on a string that can hold
    /// surrogates.
    code_points: bool,
    unicode: bool,
    /// Each capture's start and end, then the registers.
    slots: Vec<u32>,
    /// Where in `saved` each slot's old value was last written.
    saved_at: Vec<u32>,
    /// The values slots had before they were changed, to put back on backtracking.
    saved: Vec<(u32, u32)>,
    choices: Vec<Choice>,
    fuel: u64,
    /// Where more fuel comes from once `fuel` is spent.
    refill: Refill<'r>,
    memory: u64,
}

/// Where a compile or a match draws more fuel from once its budget's fuel is spent: asked
/// for the units wanted beyond what is left, it gives what it can, nothing once it has none.
pub type Refill<'r> = &'r mut dyn FnMut(u64) -> u64;

/// Takes `units` of `fuel`, drawing from `refill` what is missing; fails, taking what is
/// left, when it gives too little.
pub(super) fn charge_drawing(
    fuel: &mut u64,
    refill: &mut Refill<'_>,
    units: u64,
) -> Result<(), Stop> {
    if *fuel < units {
        *fuel = fuel.saturating_add(refill(units - *fuel));
    }
    let left = fuel.checked_sub(units);
    *fuel = left.unwrap_or(0);
    left.map(|_| ()).ok_or(Stop::Fuel)
}

impl Program {
    /// Matches the program against `input` from `last_index`, as a regular expression's
    /// `exec` does: at `last_index` only when the program is sticky, else at the first
    /// position from there on that matches, a code point at a time in Unicode mode. A
    /// `last_index` inside a surrogate pair starts at the pair in Unicode mode, and one past
    /// the end matches nothing. Every call costs a unit of fuel for each group first, the
    /// whole match among them.
    pub fn exec(
        &self,
        input: Input<'_>,
        last_index: usize,
        budget: &mut Budget,
    ) -> Result<Option<Match>, Stop> {
        self.exec_drawing(input, last_index, budget, &mut |_| 0)
    }

    /// [`Program::exec`], drawing more fuel from `refill` when the budget's is spent.
    pub fn exec_drawing(
        &self,
        input: Input<'_>,
        last_index: usize,
        budget: &mut Budget,
        mut refill: Refill<'_>,
    ) -> Result<Option<Match>, Stop> {
        // The slots and the result hold every group, whatever the match then reads.
        charge_drawing(&mut budget.fuel, &mut refill, self.names.len() as u64)?;
        // Positions are 32 bits, the largest of them kept for a capture that holds nothing.
        if u32::try_from(input.len()).is_ok_and(|length| length == NONE)
            || input.len() > NONE as usize
        {
            return Err(Stop::Memory);
        }
        if last_index > input.len() {
            return Ok(None);
        }
        let unicode =
            self.flags.contains(Flags::UNICODE) || self.flags.contains(Flags::UNICODE_SETS);
        let slots = 2 * self.names.len() + usize::from(self.registers);
        let Some(memory) = budget.memory.checked_sub(8 * slots as u64) else {
            return Err(Stop::Memory);
        };
        let mut matcher = Matcher {
            program: self,
            input,
            code_points: unicode && matches!(input, Input::Utf16(_)),
            unicode,
            slots: vec![NONE; slots],
            saved_at: vec![NONE; slots],
            saved: Vec::new(),
            choices: Vec::new(),
            fuel: budget.fuel,
            refill,
            memory,
        };
        let mut start = last_index as u32;
        if start > 0
            && matcher
                .next(start - 1)
                .is_some_and(|(_, after)| after > start)
        {
            start -= 1;
        }
        let found = loop {
            match matcher.run(start) {
                Ok(true) => break Ok(true),
                Ok(false) if self.flags.contains(Flags::STICKY) => break Ok(false),
                Ok(false) => match matcher.next(start) {
                    Some((_, after)) => start = after,
                    None => break Ok(false),
                },
                Err(stop) => break Err(stop),
            }
        };
        budget.fuel = matcher.fuel;
        let capture = |group: usize| {
            let (start, end) = (matcher.slots[2 * group], matcher.slots[2 * group + 1]);
            (start != NONE && end != NONE).then_some(start as usize..end as usize)
        };
        Ok(found?.then(|| Match {
            captures: (0..self.names.len()).map(capture).collect(),
        }))
    }
}

fn is_line_terminator(code: u32) -> bool {
    matches!(code, 0x0A | 0x0D | 0x2028 | 0x2029)
}

impl Matcher<'_, '_> {
    /// The character at `position` and the position after it; nothing at the end.
    fn next(&self, position: u32) -> Option<(u32, u32)> {
        match self.input {
            Input::Latin1(units) => Some((u32::from(*units.get(position as usize)?), position + 1)),
            Input::Utf16(units) => {
                let unit = u32::from(*units.get(position as usize)?);
                match units.get(position as usize + 1) {
                    Some(&low) if self.code_points && unit >> 10 == 0x36 && low >> 10 == 0x37 => {
                        Some((
                            0x10000 + ((unit - 0xD800) << 10) + (u32::from(low) - 0xDC00),
                            position + 2,
                        ))
                    }
                    _ => Some((unit, position + 1)),
                }
            }
        }
    }

    /// The character before `position` and the position it starts at; nothing at the start.
    fn previous(&self, position: u32) -> Option<(u32, u32)> {
        let before = position.checked_sub(1)?;
        match self.input {
            Input::Latin1(units) => Some((u32::from(units[before as usize]), before)),
            Input::Utf16(units) => {
                let unit = u32::from(units[before as usize]);
                match before.checked_sub(1).map(|high| units[high as usize]) {
                    Some(high) if self.code_points && unit >> 10 == 0x37 && high >> 10 == 0x36 => {
                        Some((
                            0x10000 + ((u32::from(high) - 0xD800) << 10) + (unit - 0xDC00),
                            before - 1,
                        ))
                    }
                    _ => Some((unit, before)),
                }
            }
        }
    }

    fn charge(&mut self, units: u64) -> Result<(), Stop> {
        charge_drawing(&mut self.fuel, &mut self.refill, units)
    }

    /// What `code` is compared as.
    fn canonical(&self, code: u32, ignore_case: bool) -> u32 {
        if ignore_case {
            unicode::canonicalize(code, self.unicode)
        } else {
            code
        }
    }

    /// Whether `code` is a word character: with `ignore_case` in Unicode mode also the two
    /// letters that fold to one.
    fn is_word(code: u32, ignore_case: bool) -> bool {
        match u8::try_from(code) {
            Ok(byte) => byte.is_ascii_alphanumeric() || byte == b'_',
            Err(_) => ignore_case && (code == 0x17F || code == 0x212A),
        }
    }

    /// Fails when the stack would pass its memory.
    fn account(&self) -> Result<(), Stop> {
        let used = CHOICE_SIZE * self.choices.len() as u64 + SAVED_SIZE * self.saved.len() as u64;
        if used > self.memory || self.saved.len() >= NONE as usize {
            Err(Stop::Memory)
        } else {
            Ok(())
        }
    }

    /// Sets a slot, keeping its old value to put back unless one is kept since the last
    /// choice already.
    fn set(&mut self, slot: usize, value: u32) -> Result<(), Stop> {
        let since = self.choices.last().map_or(0, |choice| choice.saved);
        let at = self.saved_at[slot];
        let kept = at >= since
            && self
                .saved
                .get(at as usize)
                .is_some_and(|saved| saved.0 == slot as u32);
        if !kept {
            self.saved_at[slot] = self.saved.len() as u32;
            self.saved.push((slot as u32, self.slots[slot]));
            self.account()?;
        }
        self.slots[slot] = value;
        Ok(())
    }

    fn push(&mut self, pc: u32, position: u32, kind: Kind) -> Result<(), Stop> {
        self.choices.push(Choice {
            pc,
            position,
            saved: self.saved.len() as u32,
            kind,
        });
        self.account()
    }

    /// Puts back the values saved since `saved` entries were kept.
    fn restore(&mut self, saved: u32) {
        for (slot, value) in self.saved.drain(saved as usize..).rev() {
            self.slots[slot as usize] = value;
        }
    }

    /// Goes back to the last alternative: where to continue and at which position, or
    /// nothing when none is left.
    fn backtrack(&mut self) -> Option<(usize, u32)> {
        loop {
            let Some(choice) = self.choices.pop() else {
                self.restore(0);
                return None;
            };
            self.restore(choice.saved);
            // What a lookaround holds ran out of ways: a positive one fails with it, and a
            // negative one holds.
            if choice.kind != Kind::Look {
                return Some((choice.pc as usize, choice.position));
            }
        }
    }

    /// Runs the program at `start`: whether it matches there.
    fn run(&mut self, start: u32) -> Result<bool, Stop> {
        let program = self.program;
        let registers = 2 * program.names.len();
        let (mut pc, mut position) = (0, start);
        loop {
            self.charge(1)?;
            // Each arm leaves `Some` of where to go on, or `None` to backtrack.
            let step = match program.insts[pc] {
                Inst::Match => return Ok(true),
                Inst::Char { code, ignore_case } => self
                    .next(position)
                    .filter(|(found, _)| self.canonical(*found, ignore_case) == code)
                    .map(|(_, after)| (pc + 1, after)),
                Inst::Set { set, ignore_case } => self.next(position).and_then(|(found, after)| {
                    let found = self.canonical(found, ignore_case);
                    let ranges = &program.sets[set as usize];
                    let index = ranges.partition_point(|range| range.0 <= found);
                    (index > 0 && found <= ranges[index - 1].1).then_some((pc + 1, after))
                }),
                Inst::Any => self.next(position).map(|(_, after)| (pc + 1, after)),
                Inst::Dot => self
                    .next(position)
                    .filter(|(found, _)| !is_line_terminator(*found))
                    .map(|(_, after)| (pc + 1, after)),
                Inst::Prev => self.previous(position).map(|(_, before)| (pc + 1, before)),
                Inst::LineStart { multiline } => {
                    let before = self.previous(position);
                    let holds =
                        before.is_none_or(|(code, _)| multiline && is_line_terminator(code));
                    holds.then_some((pc + 1, position))
                }
                Inst::LineEnd { multiline } => {
                    let after = self.next(position);
                    let holds = after.is_none_or(|(code, _)| multiline && is_line_terminator(code));
                    holds.then_some((pc + 1, position))
                }
                Inst::WordBoundary {
                    negate,
                    ignore_case,
                } => {
                    let word = |found: Option<(u32, u32)>| {
                        found.is_some_and(|(code, _)| Self::is_word(code, ignore_case))
                    };
                    let boundary = word(self.previous(position)) != word(self.next(position));
                    (boundary != negate).then_some((pc + 1, position))
                }
                Inst::Goto { target } => Some((target as usize, position)),
                Inst::Split { target, goto_first } => {
                    let (first, second) = if goto_first {
                        (target as usize, pc + 1)
                    } else {
                        (pc + 1, target as usize)
                    };
                    self.push(second as u32, position, Kind::Split)?;
                    Some((first, position))
                }
                Inst::Save { group, end } => {
                    self.set(2 * group as usize + usize::from(end), position)?;
                    Some((pc + 1, position))
                }
                Inst::SaveReset { first, last } => {
                    self.charge(u64::from(last - first))?;
                    for slot in 2 * first as usize..2 * last as usize + 2 {
                        self.set(slot, NONE)?;
                    }
                    Some((pc + 1, position))
                }
                Inst::BackReference {
                    list,
                    backward,
                    ignore_case,
                } => self
                    .back_reference(list, backward, ignore_case, position)?
                    .map(|position| (pc + 1, position)),
                Inst::Look { target, negate } => {
                    self.push(
                        target,
                        position,
                        if negate {
                            Kind::NegativeLook
                        } else {
                            Kind::Look
                        },
                    )?;
                    Some((pc + 1, position))
                }
                Inst::LookMatch { negate: false } => {
                    // What the lookaround holds matched: its alternatives go, the captures it
                    // set stay, and their old values stay saved for the alternatives before
                    // it.
                    let look = self
                        .choices
                        .iter()
                        .rposition(|choice| choice.kind == Kind::Look);
                    let look = look.expect("a lookaround's start is on the stack");
                    let choice = self.choices[look];
                    self.choices.truncate(look);
                    Some((choice.pc as usize, choice.position))
                }
                Inst::LookMatch { negate: true } => {
                    // What a negative lookaround holds matched: it fails, with its captures.
                    let look = self
                        .choices
                        .iter()
                        .rposition(|choice| choice.kind == Kind::NegativeLook);
                    let look = look.expect("a lookaround's start is on the stack");
                    self.restore(self.choices[look].saved);
                    self.choices.truncate(look);
                    None
                }
                Inst::SetCount { register, count } => {
                    self.set(registers + usize::from(register), count)?;
                    Some((pc + 1, position))
                }
                Inst::SetPosition { register } => {
                    self.set(registers + usize::from(register), position)?;
                    Some((pc + 1, position))
                }
                Inst::CheckAdvance { register } => (self.slots[registers + usize::from(register)]
                    != position)
                    .then_some((pc + 1, position)),
                Inst::Loop { register, target } => {
                    let slot = registers + usize::from(register);
                    let left = self.slots[slot] - 1;
                    self.set(slot, left)?;
                    Some((if left != 0 { target as usize } else { pc + 1 }, position))
                }
                Inst::LoopSplit {
                    register,
                    limit,
                    target,
                    greedy,
                    check_advance,
                } => {
                    let slot = registers + usize::from(register);
                    let left = self.slots[slot] - 1;
                    self.set(slot, left)?;
                    if left > limit {
                        Some((target as usize, position))
                    } else if check_advance && left != limit && self.slots[slot + 1] == position {
                        None
                    } else if left == 0 {
                        Some((pc + 1, position))
                    } else {
                        let (first, second) = if greedy {
                            (target as usize, pc + 1)
                        } else {
                            (pc + 1, target as usize)
                        };
                        self.push(second as u32, position, Kind::Split)?;
                        Some((first, position))
                    }
                }
            };
            (pc, position) = match step.or_else(|| self.backtrack()) {
                Some(next) => next,
                None => return Ok(false),
            };
        }
    }

    /// Matches what the first defined group of a list matched, at `position`: the position
    /// after it (before it, backwards), or nothing when the input differs. An undefined
    /// group matches the empty string. Each group looked at after the first costs a unit.
    fn back_reference(
        &mut self,
        list: u32,
        backward: bool,
        ignore_case: bool,
        position: u32,
    ) -> Result<Option<u32>, Stop> {
        let program = self.program;
        let mut defined = None;
        for (index, group) in program.lists[list as usize].iter().enumerate() {
            self.charge(u64::from(index > 0))?;
            let (start, end) = (
                self.slots[2 * *group as usize],
                self.slots[2 * *group as usize + 1],
            );
            if start != NONE && end != NONE {
                defined = Some((start, end));
                break;
            }
        }
        let Some((start, end)) = defined else {
            return Ok(Some(position));
        };
        let (mut of_group, mut of_input) = (if backward { end } else { start }, position);
        while of_group != if backward { start } else { end } {
            self.charge(1)?;
            let (group, input) = match backward {
                true => (self.previous(of_group), self.previous(of_input)),
                false => (self.next(of_group), self.next(of_input)),
            };
            let (Some((expected, group_next)), Some((found, input_next))) = (group, input) else {
                return Ok(None);
            };
            if self.canonical(expected, ignore_case) != self.canonical(found, ignore_case) {
                return Ok(None);
            }
            (of_group, of_input) = (group_next, input_next);
        }
        Ok(Some(of_input))
    }
}
