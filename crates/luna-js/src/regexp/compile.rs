//! The compiler from a pattern's tree to the matcher's program, as QuickJS's `libregexp`
//! lays its bytecode out: splits for alternatives and quantifiers, counted loops in
//! registers, lookarounds as bracketed runs, and what a lookbehind holds compiled to match
//! backwards.

use super::Flags;
use super::parse::{Node, Parsed};
use super::program::{Inst, Program, UNBOUNDED};

struct Compiler {
    insts: Vec<Inst>,
    sets: Vec<Box<[(u32, u32)]>>,
    /// The registers the loops around the node being compiled hold, and the most held at
    /// once.
    registers: u16,
    most_registers: u16,
}

/// Compiles a parsed pattern: the whole match is group 0.
pub(super) fn compile(parsed: Parsed, flags: Flags) -> Program {
    let mut compiler = Compiler {
        insts: Vec::new(),
        sets: Vec::new(),
        registers: 0,
        most_registers: 0,
    };
    compiler.emit(Inst::Save {
        group: 0,
        end: false,
    });
    compiler.node(&parsed.node, false);
    compiler.emit(Inst::Save {
        group: 0,
        end: true,
    });
    compiler.emit(Inst::Match);
    Program {
        flags,
        insts: compiler.insts,
        sets: compiler.sets,
        lists: parsed.lists,
        names: parsed.names,
        registers: compiler.most_registers,
    }
}

/// Whether a match of `node` always consumes a character, so that a loop over it needs no
/// check that an iteration advanced.
fn advances(node: &Node) -> bool {
    match node {
        Node::Char { .. } | Node::Set { .. } | Node::Any | Node::Dot => true,
        Node::Capture { node, .. } => advances(node),
        Node::Concat(nodes) => nodes.iter().any(advances),
        Node::Alternation(nodes) => nodes.iter().all(advances),
        Node::Repeat { min, node, .. } => *min > 0 && advances(node),
        _ => false,
    }
}

/// Whether a loop over `node` must make the groups inside undefined at each iteration: not
/// when the node is a plain sequence that sets every group of its own each time and reads
/// none.
fn resets_groups(node: &Node) -> bool {
    match node {
        Node::Capture { node, .. } => resets_groups(node),
        Node::Concat(nodes) => nodes.iter().any(resets_groups),
        Node::Alternation(_)
        | Node::Repeat { .. }
        | Node::Look { .. }
        | Node::BackReference { .. } => true,
        _ => false,
    }
}

impl Compiler {
    fn emit(&mut self, inst: Inst) -> usize {
        self.insts.push(inst);
        self.insts.len() - 1
    }

    fn here(&self) -> u32 {
        self.insts.len() as u32
    }

    /// Makes the instruction at `at` continue here.
    fn patch(&mut self, at: usize) {
        let here = self.here();
        match &mut self.insts[at] {
            Inst::Goto { target } | Inst::Split { target, .. } | Inst::Look { target, .. } => {
                *target = here
            }
            _ => unreachable!("only jumps are patched"),
        }
    }

    /// Takes `count` registers for a loop, until `release`.
    fn registers(&mut self, count: u16) -> u16 {
        let first = self.registers;
        self.registers += count;
        self.most_registers = self.most_registers.max(self.registers);
        first
    }

    /// Emits what matches one character: stepping back before and after it when matching
    /// backwards.
    fn character(&mut self, inst: Inst, backward: bool) {
        if backward {
            self.emit(Inst::Prev);
        }
        self.emit(inst);
        if backward {
            self.emit(Inst::Prev);
        }
    }

    fn node(&mut self, node: &Node, backward: bool) {
        match node {
            Node::Empty => {}
            Node::Char { code, ignore_case } => {
                self.character(
                    Inst::Char {
                        code: *code,
                        ignore_case: *ignore_case,
                    },
                    backward,
                );
            }
            Node::Set { set, ignore_case } => {
                self.sets.push(set.ranges().into());
                let set = self.sets.len() as u32 - 1;
                self.character(
                    Inst::Set {
                        set,
                        ignore_case: *ignore_case,
                    },
                    backward,
                );
            }
            Node::Any => self.character(Inst::Any, backward),
            Node::Dot => self.character(Inst::Dot, backward),
            Node::LineStart { multiline } => {
                self.emit(Inst::LineStart {
                    multiline: *multiline,
                });
            }
            Node::LineEnd { multiline } => {
                self.emit(Inst::LineEnd {
                    multiline: *multiline,
                });
            }
            Node::WordBoundary {
                negate,
                ignore_case,
            } => {
                self.emit(Inst::WordBoundary {
                    negate: *negate,
                    ignore_case: *ignore_case,
                });
            }
            Node::Capture { group, node } => {
                self.emit(Inst::Save {
                    group: *group,
                    end: backward,
                });
                self.node(node, backward);
                self.emit(Inst::Save {
                    group: *group,
                    end: !backward,
                });
            }
            Node::BackReference { list, ignore_case } => {
                self.emit(Inst::BackReference {
                    list: *list,
                    backward,
                    ignore_case: *ignore_case,
                });
            }
            Node::Look {
                behind,
                negate,
                node,
            } => {
                let look = self.emit(Inst::Look {
                    target: 0,
                    negate: *negate,
                });
                self.node(node, *behind);
                self.emit(Inst::LookMatch { negate: *negate });
                self.patch(look);
            }
            Node::Concat(nodes) if backward => {
                nodes.iter().rev().for_each(|node| self.node(node, true))
            }
            Node::Concat(nodes) => nodes.iter().for_each(|node| self.node(node, false)),
            Node::Alternation(nodes) => {
                let mut exits = Vec::new();
                for (index, node) in nodes.iter().enumerate() {
                    if index + 1 == nodes.len() {
                        self.node(node, backward);
                        break;
                    }
                    let split = self.emit(Inst::Split {
                        target: 0,
                        goto_first: false,
                    });
                    self.node(node, backward);
                    exits.push(self.emit(Inst::Goto { target: 0 }));
                    self.patch(split);
                }
                exits.into_iter().for_each(|exit| self.patch(exit));
            }
            Node::Repeat {
                min,
                max,
                greedy,
                groups,
                node,
            } => {
                self.repeat(node, (*min, *max), *greedy, groups, backward);
            }
        }
    }

    fn repeat(
        &mut self,
        node: &Node,
        (min, max): (u32, u32),
        greedy: bool,
        groups: &std::ops::Range<u32>,
        backward: bool,
    ) {
        // An iteration that may match nothing must not count once the owed ones are done.
        let check = !advances(node);
        let reset = (!groups.is_empty()).then(|| Inst::SaveReset {
            first: groups.start,
            last: groups.end - 1,
        });
        let reset_each = reset.filter(|_| resets_groups(node));
        let body = |compiler: &mut Compiler| {
            compiler.insts.extend(reset_each);
            compiler.node(node, backward);
        };
        if min == 0 {
            // Groups that every iteration sets are still undefined when there is none.
            if reset_each.is_none() {
                self.insts.extend(reset);
            }
            if max == 0 {
                return;
            }
            let skip = self.emit(Inst::Split {
                target: 0,
                goto_first: !greedy,
            });
            if max == 1 || max == UNBOUNDED {
                let position = self.registers(u16::from(check));
                if check {
                    self.emit(Inst::SetPosition { register: position });
                }
                body(self);
                if check {
                    self.emit(Inst::CheckAdvance { register: position });
                }
                if max == UNBOUNDED {
                    self.emit(Inst::Goto {
                        target: skip as u32,
                    });
                }
                self.registers -= u16::from(check);
            } else {
                self.counted(body, max, max, greedy, check);
            }
            self.patch(skip);
        } else if min == 1 && max == UNBOUNDED && !check {
            let start = self.here();
            body(self);
            self.emit(Inst::Split {
                target: start,
                goto_first: greedy,
            });
        } else {
            self.counted(body, max, max - min, greedy, check && min != max);
        }
    }

    /// Emits a loop that counts down from `count` in a register: iterations are owed while
    /// the count is above `limit`, and optional from there down to zero.
    fn counted(
        &mut self,
        body: impl Fn(&mut Compiler),
        count: u32,
        limit: u32,
        greedy: bool,
        check: bool,
    ) {
        let register = self.registers(1 + u16::from(check));
        self.emit(Inst::SetCount { register, count });
        let start = self.here();
        if check {
            self.emit(Inst::SetPosition {
                register: register + 1,
            });
        }
        body(self);
        self.emit(match limit {
            0 => Inst::Loop {
                register,
                target: start,
            },
            _ => Inst::LoopSplit {
                register,
                limit,
                target: start,
                greedy,
                check_advance: check,
            },
        });
        self.registers -= 1 + u16::from(check);
    }
}
