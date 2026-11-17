//! The parser of ECMAScript 2025's pattern syntax: a recursive descent over the pattern's
//! code units to a tree, with the early errors at their positions. In Unicode mode (`u` or
//! `v`) the pattern is read as code points; outside it the legacy syntax of web browsers is
//! accepted.

use std::collections::{BTreeMap, BTreeSet};

use super::exec::{Refill, charge_drawing};
use super::program::UNBOUNDED;
use super::{Budget, Error, Flags, Stop};
use crate::unicode::{self, CharSet};

/// How deep disjunctions and classes may nest in units, the pattern's own disjunction
/// counted, so 1,023 groups inside one another: as deep as a source's tree, which a pattern
/// in a source nests in, and what keeps the parser, the compiler and the tree's release
/// within the stack a compile of the deepest source takes.
const MAX_DEPTH: u32 = crate::syntax::MAX_DEPTH;

/// The units of a class, whose recursion takes about twice a group's stack.
const CLASS_UNITS: u32 = 2;

/// How many groups a pattern may have.
const MAX_GROUPS: usize = 0xFFFF;

/// A pattern's tree. Characters and sets that ignore case are already canonicalized.
pub(super) enum Node {
    /// Matches the empty string.
    Empty,
    Char {
        code: u32,
        ignore_case: bool,
    },
    /// A character of the set at `set` of the parsed pattern's sets.
    Set {
        set: u32,
        ignore_case: bool,
    },
    /// `.` with the flag `s`.
    Any,
    /// `.` without it.
    Dot,
    LineStart {
        multiline: bool,
    },
    LineEnd {
        multiline: bool,
    },
    WordBoundary {
        negate: bool,
        ignore_case: bool,
    },
    Capture {
        group: u32,
        node: Box<Node>,
    },
    /// A reference to the groups in the list at `list` of the parsed pattern's lists.
    BackReference {
        list: u32,
        ignore_case: bool,
    },
    Look {
        behind: bool,
        negate: bool,
        node: Box<Node>,
    },
    /// `max` is `UNBOUNDED` for no upper bound; `groups` are the groups inside `node`, and
    /// `advances` is whether a match of `node` always consumes a character.
    Repeat {
        min: u32,
        max: u32,
        greedy: bool,
        groups: std::ops::Range<u32>,
        advances: bool,
        node: Box<Node>,
    },
    Concat(Vec<Node>),
    Alternation(Vec<Node>),
}

/// Whether a match of `node` always consumes a character, so that a loop over it needs no
/// check that an iteration advanced. A repeat inside knows it of what it repeats, so no node
/// is asked again by the repeats around it.
fn advances(node: &Node) -> bool {
    match node {
        Node::Char { .. } | Node::Set { .. } | Node::Any | Node::Dot => true,
        Node::Capture { node, .. } => advances(node),
        Node::Concat(nodes) => nodes.iter().any(advances),
        Node::Alternation(nodes) => nodes.iter().all(advances),
        Node::Repeat { min, advances, .. } => *min > 0 && *advances,
        _ => false,
    }
}

/// A parsed pattern.
pub(super) struct Parsed {
    pub node: Node,
    /// Each group's name, the whole match first.
    pub names: Vec<Option<Box<str>>>,
    /// The groups each back reference names.
    pub lists: Vec<Box<[u32]>>,
    /// The sets of the tree, each once: ranges in order, both ends inside.
    pub sets: Vec<Box<[(u32, u32)]>>,
}

/// Why parsing or compiling ended without a program: the pattern is wrong, or the budget ran
/// out.
pub(super) enum Failure {
    Syntax(Error),
    Stop(Stop),
}

impl From<Stop> for Failure {
    fn from(stop: Stop) -> Failure {
        Failure::Stop(stop)
    }
}

fn fail_at<T>(message: &'static str, position: usize) -> Result<T, Failure> {
    Err(Failure::Syntax(Error { message, position }))
}

/// What a class holds: characters and, with `v`, strings of none or several characters.
#[derive(Default)]
struct ClassSet {
    set: CharSet,
    strings: BTreeSet<Vec<u32>>,
    /// Whether the class's syntax allows it to hold strings, whatever it holds.
    may_contain_strings: bool,
}

impl ClassSet {
    fn of(set: CharSet) -> ClassSet {
        ClassSet {
            set,
            ..ClassSet::default()
        }
    }

    /// How many ranges and strings the class holds: what reading all of it costs.
    fn held(&self) -> usize {
        self.set.ranges().len() + self.strings.len()
    }
}

/// One element of a class or one escape: a character, or a set.
enum Atom {
    Char(u32),
    Set(ClassSet),
}

struct Parser<'a> {
    pattern: &'a [u16],
    at: usize,
    /// What is left of the fuel, and of the memory once the program's parts made so far are
    /// counted: the names, the lists and the sets.
    budget: &'a mut Budget,
    /// Where more fuel comes from once the budget's is spent.
    refill: Refill<'a>,
    /// `u` or `v`.
    unicode: bool,
    /// `v`.
    unicode_sets: bool,
    // The three flags a group's modifiers change for what it encloses.
    ignore_case: bool,
    multiline: bool,
    dot_all: bool,
    /// Whether what is read is matched backwards, inside a lookbehind.
    backward: bool,
    depth: u32,
    names: Vec<Option<Box<str>>>,
    /// The groups of the whole pattern, counted before parsing, for references forward.
    group_count: u64,
    /// Whether the pattern has a named group anywhere, which makes `\k` a reference outside
    /// Unicode mode too.
    has_named_groups: bool,
    /// How many named groups there were when each disjunction being read started, and when
    /// its alternative being read started: the innermost disjunction last.
    open: Vec<(usize, usize)>,
    /// How many named groups there are, and which of them took each name last.
    named: usize,
    latest: BTreeMap<Box<str>, usize>,
    lists: Vec<Box<[u32]>>,
    /// The names references are made by: the list all references to a name share, and where
    /// the first of them is written.
    references: BTreeMap<Box<str>, (u32, usize)>,
    /// Each set of the tree and its place among the parsed pattern's sets.
    sets: BTreeMap<Box<[(u32, u32)]>, u32>,
    /// The characters that may start a group's name and those that may follow, once a name
    /// has asked for one outside ASCII.
    id_start: Option<CharSet>,
    id_continue: Option<CharSet>,
}

/// The accounted sizes of a program's parts: a name without its text, and a list or a set
/// without its entries.
const HEADER_SIZE: u64 = 16;

/// Parses `pattern`, taking from `budget` the fuel of the work that grows faster than the
/// pattern and the memory of the names, lists and sets the program will hold.
pub(super) fn parse(
    pattern: &[u16],
    flags: Flags,
    budget: &mut Budget,
    refill: Refill<'_>,
) -> Result<Parsed, Failure> {
    let (group_count, has_named_groups) = count_groups(pattern);
    // The whole match is a group without a name.
    budget.grow(HEADER_SIZE)?;
    let mut parser = Parser {
        pattern,
        at: 0,
        budget,
        refill,
        unicode: flags.contains(Flags::UNICODE) || flags.contains(Flags::UNICODE_SETS),
        unicode_sets: flags.contains(Flags::UNICODE_SETS),
        ignore_case: flags.contains(Flags::IGNORE_CASE),
        multiline: flags.contains(Flags::MULTILINE),
        dot_all: flags.contains(Flags::DOT_ALL),
        backward: false,
        depth: 0,
        names: vec![None],
        group_count,
        has_named_groups,
        open: Vec::new(),
        named: 0,
        latest: BTreeMap::new(),
        lists: Vec::new(),
        references: BTreeMap::new(),
        sets: BTreeMap::new(),
        id_start: None,
        id_continue: None,
    };
    let node = parser.disjunction()?;
    if parser.at < pattern.len() {
        return parser.fail("unmatched ')'");
    }
    if !parser.references.is_empty() {
        let mut groups_of: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
        for (group, name) in parser.names.iter().enumerate() {
            if let Some(name) = name {
                groups_of.entry(name).or_default().push(group as u32);
            }
        }
        // The first reference written to a name that no group has.
        let unnamed = parser
            .references
            .iter()
            .filter_map(|(name, (_, position))| {
                (!groups_of.contains_key(&**name)).then_some(*position)
            });
        if let Some(position) = unnamed.min() {
            return fail_at("reference to a group name that is not defined", position);
        }
        for (name, (list, _)) in &parser.references {
            let groups = groups_of.remove(&**name).unwrap_or_default();
            parser.budget.grow(HEADER_SIZE + 4 * groups.len() as u64)?;
            parser.lists[*list as usize] = groups.into();
        }
    }
    let mut sets = vec![Box::default(); parser.sets.len()];
    for (set, index) in parser.sets {
        sets[index as usize] = set;
    }
    Ok(Parsed {
        node,
        names: parser.names,
        lists: parser.lists,
        sets,
    })
}

/// How many groups `pattern` has, and whether one of them is named: a pass over the units
/// that skips escapes and classes, as QuickJS makes it.
fn count_groups(pattern: &[u16]) -> (u64, bool) {
    let is = |at: usize, unit: char| pattern.get(at) == Some(&(unit as u16));
    let (mut count, mut named) = (0, false);
    let mut at = 0;
    while at < pattern.len() {
        if is(at, '\\') {
            at += 1;
        } else if is(at, '[') {
            at += 1;
            while at < pattern.len() && !is(at, ']') {
                at += 1 + usize::from(is(at, '\\'));
            }
        } else if is(at, '(') {
            if !is(at + 1, '?') {
                count += 1;
            } else if is(at + 2, '<') && !is(at + 3, '=') && !is(at + 3, '!') {
                count += 1;
                named = true;
            }
        }
        at += 1;
    }
    (count, named)
}

fn is_syntax_character(unit: u32) -> bool {
    char::from_u32(unit).is_some_and(|unit| "^$\\.*+?()[]{}|/".contains(unit))
}

impl Parser<'_> {
    fn fail<T>(&self, message: &'static str) -> Result<T, Failure> {
        fail_at(message, self.at)
    }

    /// The code unit `offset` units ahead.
    fn unit(&self, offset: usize) -> Option<u32> {
        self.pattern
            .get(self.at + offset)
            .map(|unit| u32::from(*unit))
    }

    fn is(&self, unit: char) -> bool {
        self.unit(0) == Some(u32::from(unit))
    }

    fn is_at(&self, offset: usize, unit: char) -> bool {
        self.unit(offset) == Some(u32::from(unit))
    }

    fn eat(&mut self, unit: char) -> bool {
        let found = self.is(unit);
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, unit: char, message: &'static str) -> Result<(), Failure> {
        if self.eat(unit) {
            Ok(())
        } else {
            self.fail(message)
        }
    }

    /// Reads the character at the position, which is not the end: a code point when `pairs`
    /// joins a surrogate pair, else a code unit.
    fn character(&mut self, pairs: bool) -> u32 {
        let unit = self.unit(0).expect("the position is before the end");
        self.at += 1;
        match self.unit(0) {
            Some(low)
                if pairs && (0xD800..0xDC00).contains(&unit) && (0xDC00..0xE000).contains(&low) =>
            {
                self.at += 1;
                0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00)
            }
            _ => unit,
        }
    }

    /// Reads decimal digits, when there is one: their number, or the largest a `u64` holds
    /// when it is larger.
    fn digits(&mut self) -> Option<u64> {
        let start = self.at;
        let mut value = 0u64;
        while let Some(digit) = self
            .unit(0)
            .and_then(|unit| char::from_u32(unit)?.to_digit(10))
        {
            value = value.saturating_mul(10).saturating_add(u64::from(digit));
            self.at += 1;
        }
        (self.at > start).then_some(value)
    }

    /// Reads `count` hexadecimal digits, or none when they are not all there.
    fn hex(&mut self, count: usize) -> Option<u32> {
        let mut value = 0;
        for offset in 0..count {
            value = value << 4 | char::from_u32(self.unit(offset)?)?.to_digit(16)?;
        }
        self.at += count;
        Some(value)
    }

    /// Reads what follows `\u`: four digits, or with `extended` a code point in braces or a
    /// surrogate pair written as two escapes. Reads nothing when it is none of them.
    fn unicode_escape(&mut self, extended: bool) -> Option<u32> {
        let start = self.at;
        if extended && self.eat('{') {
            let mut value = 0u32;
            let mut digits = 0;
            while let Some(digit) = self
                .unit(0)
                .and_then(|unit| char::from_u32(unit)?.to_digit(16))
            {
                value = (value << 4 | digit).min(0x11_0000);
                digits += 1;
                self.at += 1;
            }
            if digits > 0 && value <= 0x10_FFFF && self.eat('}') {
                return Some(value);
            }
            self.at = start;
            return None;
        }
        let unit = self.hex(4)?;
        let after = self.at;
        if extended
            && (0xD800..0xDC00).contains(&unit)
            && self.eat('\\')
            && self.eat('u')
            && let Some(low) = self.hex(4).filter(|low| (0xDC00..0xE000).contains(low))
        {
            return Some(0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00));
        }
        self.at = after;
        Some(unit)
    }

    fn enter(&mut self, units: u32) -> Result<(), Failure> {
        self.depth += units;
        if self.depth > MAX_DEPTH {
            self.fail("regular expression nested too deeply")
        } else {
            Ok(())
        }
    }

    fn disjunction(&mut self) -> Result<Node, Failure> {
        self.enter(1)?;
        // A name may be given again in another alternative of the same disjunction.
        self.open.push((self.named, self.named));
        let mut alternatives = Vec::new();
        loop {
            alternatives.push(self.alternative()?);
            if !self.eat('|') {
                break;
            }
            self.open.last_mut().expect("pushed above").1 = self.named;
        }
        self.open.pop();
        self.depth -= 1;
        Ok(match alternatives.len() {
            1 => alternatives.remove(0),
            _ => Node::Alternation(alternatives),
        })
    }

    fn alternative(&mut self) -> Result<Node, Failure> {
        let mut terms = Vec::new();
        while self.at < self.pattern.len() && !self.is('|') && !self.is(')') {
            terms.push(self.term()?);
        }
        Ok(match terms.len() {
            0 => Node::Empty,
            1 => terms.remove(0),
            _ => Node::Concat(terms),
        })
    }

    fn char_node(&self, code: u32) -> Node {
        let code = if self.ignore_case {
            unicode::canonicalize(code, self.unicode)
        } else {
            code
        };
        Node::Char {
            code,
            ignore_case: self.ignore_case,
        }
    }

    /// A class as a tree: its strings from the longest, then its characters, then the empty
    /// string when it holds it. The strings are a tree of their characters in the order they
    /// are read, so a search tries only those that start with what it reads, a longer one
    /// before the one it continues; a choice among more than four characters is guarded by a
    /// lookaround of the set of them, by halves, and the class's first characters by one
    /// such set. Building the tree costs a unit for each character of the strings.
    fn class_node(&mut self, class: ClassSet) -> Result<Node, Failure> {
        let ignore_case = self.ignore_case;
        let mut strings: Vec<Vec<u32>> = class
            .strings
            .iter()
            .filter(|string| !string.is_empty())
            .map(|string| match self.backward {
                true => string.iter().rev().copied().collect(),
                false => string.clone(),
            })
            .collect();
        let has_empty = class.strings.contains(&Vec::new());
        if strings.is_empty() && !has_empty {
            let set = self.set(&class.set)?;
            return Ok(Node::Set { set, ignore_case });
        }
        self.gain(strings.iter().map(Vec::len).sum())?;
        strings.sort_unstable();
        let mut alternatives = Vec::new();
        let mut first = CharSet::new();
        strings
            .iter()
            .for_each(|string| first.add(string[0], string[0]));
        let mut firsts: Vec<u32> = strings.iter().map(|string| string[0]).collect();
        firsts.dedup();
        if !strings.is_empty() {
            alternatives.push(self.strings_node(&strings, 0)?);
        }
        if !class.set.is_empty() {
            let set = self.set(&class.set)?;
            alternatives.push(Node::Set { set, ignore_case });
        }
        let mut node = match alternatives.len() {
            1 => alternatives.pop().expect("one"),
            _ => Node::Alternation(alternatives),
        };
        if has_empty {
            return Ok(Node::Alternation(vec![node, Node::Empty]));
        }
        if firsts.len() > 4 {
            first.union(&class.set);
            node = self.guarded(&first, node)?;
        }
        Ok(node)
    }

    /// The strings that share their first `depth` characters, in order, as a tree of what
    /// follows those: each next character and the tree after it, then the end of the string
    /// that ends there. Past `TRIE_DEPTH` characters, or for one string, the rest is written
    /// out, the longest first.
    fn strings_node(&mut self, strings: &[Vec<u32>], depth: usize) -> Result<Node, Failure> {
        const TRIE_DEPTH: usize = 16;
        let ignore_case = self.ignore_case;
        let ends = strings[0].len() == depth;
        let rest = &strings[usize::from(ends)..];
        let mut children = Vec::new();
        let mut start = 0;
        while start < rest.len() {
            let code = rest[start][depth];
            let end = start
                + rest[start..]
                    .iter()
                    .take_while(|s| s[depth] == code)
                    .count();
            let group = &rest[start..end];
            let node = match group.len() == 1 || depth >= TRIE_DEPTH {
                true => {
                    let mut written: Vec<&Vec<u32>> = group.iter().collect();
                    written.sort_by_key(|string| std::cmp::Reverse(string.len()));
                    let written: Vec<Node> = written
                        .into_iter()
                        .map(|string| {
                            let characters = string[depth..]
                                .iter()
                                .map(|code| Node::Char {
                                    code: *code,
                                    ignore_case,
                                })
                                .collect();
                            self.read_in_order(characters)
                        })
                        .collect();
                    match written.len() {
                        1 => written.into_iter().next().expect("one"),
                        _ => Node::Alternation(written),
                    }
                }
                false => {
                    let after = self.strings_node(group, depth + 1)?;
                    let character = Node::Char { code, ignore_case };
                    self.read_in_order(vec![character, after])
                }
            };
            children.push((code, node));
            start = end;
        }
        let node = self.choice(children)?;
        Ok(match ends {
            true => Node::Alternation(vec![node, Node::Empty]),
            false => node,
        })
    }

    /// The alternatives that each start with a different character: in order when they are
    /// four or fewer, else two halves each guarded by the set of its characters.
    fn choice(&mut self, mut children: Vec<(u32, Node)>) -> Result<Node, Failure> {
        if children.len() <= 4 {
            let mut nodes: Vec<Node> = children.into_iter().map(|(_, node)| node).collect();
            return Ok(match nodes.len() {
                1 => nodes.pop().expect("one"),
                _ => Node::Alternation(nodes),
            });
        }
        let right = children.split_off(children.len() / 2);
        let mut halves = Vec::new();
        for half in [children, right] {
            let set = CharSet::from_ranges(half.iter().map(|(code, _)| (*code, *code)));
            let node = self.choice(half)?;
            halves.push(self.guarded(&set, node)?);
        }
        Ok(Node::Alternation(halves))
    }

    /// `node` after a lookaround, in the direction of reading, that the next character is in
    /// `set`.
    fn guarded(&mut self, set: &CharSet, node: Node) -> Result<Node, Failure> {
        self.gain(set.ranges().len())?;
        let set = self.set(set)?;
        let guard = Node::Look {
            behind: self.backward,
            negate: false,
            node: Box::new(Node::Set {
                set,
                ignore_case: self.ignore_case,
            }),
        };
        Ok(self.read_in_order(vec![guard, node]))
    }

    /// `nodes` as they are read: a lookbehind compiles a sequence from its end.
    fn read_in_order(&self, mut nodes: Vec<Node>) -> Node {
        if self.backward {
            nodes.reverse();
        }
        Node::Concat(nodes)
    }

    /// The place of `set` among the parsed pattern's sets: a new one when no set of the
    /// pattern so far is equal to it.
    fn set(&mut self, set: &CharSet) -> Result<u32, Failure> {
        let next = self.sets.len() as u32;
        if let Some(index) = self.sets.get(set.ranges()) {
            return Ok(*index);
        }
        self.budget
            .grow(HEADER_SIZE + 8 * set.ranges().len() as u64)?;
        self.sets.insert(set.ranges().into(), next);
        Ok(next)
    }

    fn atom_node(&mut self, atom: Atom) -> Result<Node, Failure> {
        match atom {
            Atom::Char(code) => Ok(self.char_node(code)),
            Atom::Set(class) => self.class_node(class),
        }
    }

    fn term(&mut self) -> Result<Node, Failure> {
        let first_group = self.names.len() as u32;
        let unit = self.unit(0).expect("a term starts before the end");
        let (node, quantifiable) = match char::from_u32(unit).unwrap_or('\u{FFFD}') {
            '^' => {
                self.at += 1;
                (
                    Node::LineStart {
                        multiline: self.multiline,
                    },
                    false,
                )
            }
            '$' => {
                self.at += 1;
                (
                    Node::LineEnd {
                        multiline: self.multiline,
                    },
                    false,
                )
            }
            '.' => {
                self.at += 1;
                (if self.dot_all { Node::Any } else { Node::Dot }, true)
            }
            '*' | '+' | '?' => return self.fail("nothing to repeat"),
            '{' if self.unicode => return self.fail("nothing to repeat"),
            '{' => {
                // Outside Unicode mode a brace that does not open a quantifier is itself.
                let start = self.at;
                if self.braces()?.is_some() {
                    self.at = start;
                    return self.fail("nothing to repeat");
                }
                self.at += 1;
                (self.char_node(unit), true)
            }
            '}' | ']' if self.unicode => return self.fail("unmatched bracket"),
            '(' => self.group()?,
            '[' => {
                let class = self.class()?;
                (self.class_node(class)?, true)
            }
            '\\' => self.atom_escape()?,
            _ => {
                let code = self.character(self.unicode);
                (self.char_node(code), true)
            }
        };
        if !quantifiable {
            return Ok(node);
        }
        let bounds = match self.unit(0).and_then(char::from_u32) {
            Some('*') => Some((0, UNBOUNDED)),
            Some('+') => Some((1, UNBOUNDED)),
            Some('?') => Some((0, 1)),
            Some('{') => None,
            _ => return Ok(node),
        };
        let (min, max) = match bounds {
            Some(bounds) => {
                self.at += 1;
                bounds
            }
            None => match self.braces()? {
                Some(bounds) => bounds,
                None => return Ok(node),
            },
        };
        let greedy = !self.eat('?');
        let groups = first_group..self.names.len() as u32;
        Ok(Node::Repeat {
            min,
            max,
            greedy,
            groups,
            advances: advances(&node),
            node: Box::new(node),
        })
    }

    /// Reads `{n}`, `{n,}` or `{n,m}` at the position: the bounds, or nothing read when the
    /// braces are not a quantifier, which Unicode mode does not allow.
    fn braces(&mut self) -> Result<Option<(u32, u32)>, Failure> {
        let start = self.at;
        let pattern = self.pattern;
        // A number with the digits it is written with, the zeros before it left out.
        let number = |parser: &mut Self| {
            let from = parser.at;
            let value = parser.digits()?;
            let written = &pattern[from..parser.at];
            let zeros = written.iter().take_while(|digit| **digit == 0x30).count();
            Some((value, &written[zeros..]))
        };
        self.at += 1;
        let min = number(self);
        // No number after the comma is no upper bound.
        let comma = self.eat(',');
        let open = comma && self.is('}');
        let max = if comma && !open { number(self) } else { min };
        let (Some((min, min_written)), Some((max, max_written)), true) = (min, max, self.eat('}'))
        else {
            self.at = start;
            return if self.unicode {
                self.fail("incomplete quantifier")
            } else {
                Ok(None)
            };
        };
        // The numbers are compared as written: the values stop at the largest a `u64` holds.
        if (max_written.len(), max_written) < (min_written.len(), min_written) {
            return fail_at("numbers out of order in a quantifier", start);
        }
        let bound = |count: u64| count.min(u64::from(UNBOUNDED)) as u32;
        Ok(Some((
            bound(min),
            if open { UNBOUNDED } else { bound(max) },
        )))
    }

    /// Reads a group, at its `(`: the tree and whether a quantifier may follow.
    fn group(&mut self) -> Result<(Node, bool), Failure> {
        let start = self.at;
        if !self.is_at(1, '?') {
            self.at += 1;
            return self.capture(None);
        }
        match self.unit(2).and_then(char::from_u32) {
            Some(':') => {
                self.at += 3;
                let node = self.disjunction()?;
                self.expect(')', "unterminated group")?;
                Ok((node, true))
            }
            Some('=' | '!') => {
                let negate = self.is_at(2, '!');
                self.at += 3;
                // Outside Unicode mode a lookahead takes a quantifier.
                Ok((self.look(false, negate)?, !self.unicode))
            }
            Some('<') if self.is_at(3, '=') || self.is_at(3, '!') => {
                let negate = self.is_at(3, '!');
                self.at += 4;
                Ok((self.look(true, negate)?, false))
            }
            Some('<') => {
                self.at += 3;
                let name = self.group_name()?;
                // The last group of the name may match with this one unless the innermost
                // disjunction still being read that holds it has it in an earlier
                // alternative. The groups of the name before it are apart from it, and so
                // from this one whenever it is.
                if let Some(&last) = self.latest.get(&name) {
                    let holds = self.open.partition_point(|(start, _)| *start <= last) - 1;
                    if self.open[holds].1 <= last {
                        return fail_at("duplicate group name", start);
                    }
                }
                self.latest.insert(name.clone(), self.named);
                self.named += 1;
                self.capture(Some(name))
            }
            Some('i' | 'm' | 's' | '-') => {
                self.at += 2;
                let add = self.modifiers()?;
                let remove = if self.eat('-') {
                    self.modifiers()?
                } else {
                    [false; 3]
                };
                let none = !add.contains(&true) && !remove.contains(&true);
                if none || (0..3).any(|flag| add[flag] && remove[flag]) || !self.eat(':') {
                    return fail_at("invalid modifiers", start);
                }
                let outer = [self.ignore_case, self.multiline, self.dot_all];
                let inner: Vec<bool> = (0..3)
                    .map(|flag| (outer[flag] || add[flag]) && !remove[flag])
                    .collect();
                [self.ignore_case, self.multiline, self.dot_all] = [inner[0], inner[1], inner[2]];
                let node = self.disjunction()?;
                self.expect(')', "unterminated group")?;
                [self.ignore_case, self.multiline, self.dot_all] = outer;
                Ok((node, true))
            }
            _ => fail_at("invalid group", start),
        }
    }

    /// Reads a run of the modifiers `i`, `m` and `s`: which of them, in that order.
    fn modifiers(&mut self) -> Result<[bool; 3], Failure> {
        let mut found = [false; 3];
        while let Some(flag) = self
            .unit(0)
            .and_then(char::from_u32)
            .and_then(|unit| "ims".find(unit))
        {
            if found[flag] {
                return self.fail("modifier given twice");
            }
            found[flag] = true;
            self.at += 1;
        }
        Ok(found)
    }

    fn capture(&mut self, name: Option<Box<str>>) -> Result<(Node, bool), Failure> {
        if self.names.len() > MAX_GROUPS {
            return self.fail("too many groups");
        }
        let group = self.names.len() as u32;
        let name_size = name.as_ref().map_or(0, |name| name.len());
        self.budget.grow(HEADER_SIZE + name_size as u64)?;
        self.names.push(name);
        let node = self.disjunction()?;
        self.expect(')', "unterminated group")?;
        Ok((
            Node::Capture {
                group,
                node: Box::new(node),
            },
            true,
        ))
    }

    fn look(&mut self, behind: bool, negate: bool) -> Result<Node, Failure> {
        let outer = std::mem::replace(&mut self.backward, behind);
        let node = self.disjunction();
        self.backward = outer;
        let node = node?;
        self.expect(')', "unterminated group")?;
        Ok(Node::Look {
            behind,
            negate,
            node: Box::new(node),
        })
    }

    /// Reads a group's name up to its `>`, after the `<`: an identifier, whose characters
    /// may be written as `\u` escapes.
    fn group_name(&mut self) -> Result<Box<str>, Failure> {
        let mut name = String::new();
        while !self.eat('>') {
            let code = match self.unit(0) {
                None => return self.fail("unterminated group name"),
                Some(0x5C) => {
                    self.at += 1;
                    let escape = if self.eat('u') {
                        self.unicode_escape(true)
                    } else {
                        None
                    };
                    match escape {
                        Some(code) => code,
                        None => return self.fail("invalid group name"),
                    }
                }
                Some(_) => self.character(true),
            };
            let dollar = code == u32::from('$');
            let allowed = match name.is_empty() {
                true => self.identifier(code, false)? || dollar || code == u32::from('_'),
                false => self.identifier(code, true)? || dollar || code == 0x200C || code == 0x200D,
            };
            match char::from_u32(code).filter(|_| allowed) {
                Some(character) => name.push(character),
                None => return self.fail("invalid group name"),
            }
        }
        if name.is_empty() {
            self.fail("invalid group name")
        } else {
            Ok(name.into())
        }
    }

    /// Whether `code` may start an identifier, or with `continues` follow in one. The first
    /// character outside ASCII asked of either costs the ranges of its property, which are
    /// searched from then on.
    fn identifier(&mut self, code: u32, continues: bool) -> Result<bool, Failure> {
        if code < 0x80 {
            return Ok(match continues {
                true => unicode::is_id_continue(code),
                false => unicode::is_id_start(code),
            });
        }
        let (set, name) = match continues {
            true => (&mut self.id_continue, "ID_Continue"),
            false => (&mut self.id_start, "ID_Start"),
        };
        if set.is_none() {
            let read = unicode::binary_property(name).unwrap_or_default();
            charge_drawing(
                &mut self.budget.fuel,
                &mut self.refill,
                read.ranges().len() as u64,
            )?;
            *set = Some(read);
        }
        Ok(set.as_ref().is_some_and(|set| set.contains(code)))
    }

    /// Reads an escape that is a term, at its `\`: an assertion, a back reference, or what
    /// an escape is in a class too.
    fn atom_escape(&mut self) -> Result<(Node, bool), Failure> {
        let start = self.at;
        let ignore_case = self.ignore_case;
        match self.unit(1).and_then(char::from_u32) {
            Some('b' | 'B') => {
                let negate = self.is_at(1, 'B');
                self.at += 2;
                Ok((
                    Node::WordBoundary {
                        negate,
                        ignore_case: ignore_case && self.unicode,
                    },
                    false,
                ))
            }
            // Without a named group anywhere, `\k` is the letter outside Unicode mode.
            Some('k') if self.unicode || self.has_named_groups => {
                self.at += 2;
                if !self.eat('<') {
                    return self.fail("invalid named reference");
                }
                let name = self.group_name()?;
                // The list is filled when every group is read.
                let next = self.lists.len() as u32;
                let (list, _) = *self.references.entry(name).or_insert((next, start));
                if list == next {
                    self.lists.push(Box::default());
                }
                Ok((Node::BackReference { list, ignore_case }, true))
            }
            Some('1'..='9') => {
                self.at += 1;
                let group = self.digits().unwrap_or(0);
                if group <= self.group_count {
                    self.budget.grow(HEADER_SIZE + 4)?;
                    self.lists.push(Box::new([group as u32]));
                    return Ok((
                        Node::BackReference {
                            list: self.lists.len() as u32 - 1,
                            ignore_case,
                        },
                        true,
                    ));
                }
                self.at = start;
                if self.unicode {
                    return self.fail("reference to a group that is not defined");
                }
                // Outside Unicode mode it is an octal escape or the digit.
                let atom = self.escape(false)?;
                Ok((self.atom_node(atom)?, true))
            }
            _ => {
                let atom = self.escape(false)?;
                Ok((self.atom_node(atom)?, true))
            }
        }
    }

    /// Reads an escape, at its `\`: a character, or a set of them.
    fn escape(&mut self, in_class: bool) -> Result<Atom, Failure> {
        let start = self.at;
        let Some(unit) = self.unit(1) else {
            return self.fail("\\ at end of pattern");
        };
        self.at += 2;
        let invalid = fail_at("invalid escape", start);
        let code = match char::from_u32(unit).unwrap_or('\u{FFFD}') {
            letter @ ('d' | 'D' | 's' | 'S' | 'w' | 'W') => {
                let ranges = match letter.to_ascii_lowercase() {
                    'd' => &DIGITS[..],
                    's' => &unicode::WHITE_SPACE[..],
                    _ => &WORD_CHARACTERS[..],
                };
                let mut set = CharSet::from_ranges(ranges.iter().copied());
                if letter.is_ascii_uppercase() {
                    set.invert();
                }
                self.gain(set.ranges().len())?;
                return Ok(Atom::Set(ClassSet::of(set)));
            }
            'p' | 'P' if self.unicode => {
                return Ok(Atom::Set(self.property(unit == 0x50)?));
            }
            'f' => 0x0C,
            'n' => 0x0A,
            'r' => 0x0D,
            't' => 0x09,
            'v' => 0x0B,
            'b' if in_class => 0x08,
            '-' if in_class && self.unicode => unit,
            'c' => {
                let letter = self.unit(0).and_then(char::from_u32).filter(|letter| {
                    let legacy =
                        in_class && !self.unicode && (letter.is_ascii_digit() || *letter == '_');
                    letter.is_ascii_alphabetic() || legacy
                });
                match letter {
                    Some(letter) => {
                        self.at += 1;
                        u32::from(letter) & 0x1F
                    }
                    None if self.unicode => return invalid,
                    // The backslash is itself, and the `c` is read after it.
                    None => {
                        self.at = start + 1;
                        0x5C
                    }
                }
            }
            '0' if self.unicode => match self.unit(0).and_then(char::from_u32) {
                Some('0'..='9') => return invalid,
                _ => 0,
            },
            digit @ '0'..='7' if !self.unicode => {
                // An octal escape of up to three digits and at most 255.
                let mut code = digit.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    match self
                        .unit(0)
                        .and_then(|unit| char::from_u32(unit)?.to_digit(8))
                    {
                        Some(digit) if code < 0o40 => {
                            code = code << 3 | digit;
                            self.at += 1;
                        }
                        _ => break,
                    }
                }
                code
            }
            'x' => match self.hex(2) {
                Some(code) => code,
                None if self.unicode => return invalid,
                None => unit,
            },
            'u' => match self.unicode_escape(self.unicode) {
                Some(code) => code,
                None if self.unicode => return invalid,
                None => unit,
            },
            _ if is_syntax_character(unit) => unit,
            _ if self.unicode => return invalid,
            'k' if self.has_named_groups => return invalid,
            // Outside Unicode mode any other character stands for itself.
            _ => unit,
        };
        Ok(Atom::Char(code))
    }

    /// Reads the braces of `\p` or `\P`: the code points of the property they name, or with
    /// `v` the code points and strings of a property of strings. It costs a unit for each
    /// byte of the tables read for it, for each range of the set, for each character of it
    /// that its canonical form replaces, and for each code point of its strings.
    fn property(&mut self, negate: bool) -> Result<ClassSet, Failure> {
        let start = self.at;
        let word = |parser: &mut Self| {
            let from = parser.at;
            let part = |unit: u32| {
                char::from_u32(unit).is_some_and(|unit| unit.is_ascii_alphanumeric() || unit == '_')
            };
            while parser.unit(0).is_some_and(part) {
                parser.at += 1;
            }
            String::from_utf16_lossy(&parser.pattern[from..parser.at])
        };
        if !self.eat('{') {
            return self.fail("invalid property name");
        }
        let name = word(self);
        let value = self.eat('=').then(|| word(self));
        if !self.eat('}') {
            return self.fail("invalid property name");
        }
        let Some((mut set, read)) = unicode::property(&name, value.as_deref()) else {
            let strings = match value {
                None => unicode::property_of_strings(&name),
                Some(_) => None,
            };
            let Some((set, strings)) = strings else {
                return fail_at("unknown property name or value", start);
            };
            if !self.unicode_sets || negate {
                let message = "a property of strings needs the flag v and cannot be negated";
                return fail_at(message, start);
            }
            return self.strings_property(set, strings);
        };
        // With `v` the complement is taken among the canonical characters; without it the
        // complement is canonicalized.
        let mut replaced = 0;
        if self.ignore_case && self.unicode_sets {
            replaced = set.canonicalize(true);
        }
        if negate {
            set.invert();
        }
        if self.ignore_case && !self.unicode_sets {
            replaced = set.canonicalize(true);
        }
        self.gain(read + set.ranges().len() + replaced)?;
        Ok(ClassSet::of(set))
    }

    /// The class of a property of strings, canonicalized when case is ignored.
    fn strings_property(
        &mut self,
        mut set: CharSet,
        strings: Vec<Vec<u32>>,
    ) -> Result<ClassSet, Failure> {
        let mut replaced = 0;
        if self.ignore_case {
            replaced = set.canonicalize(true);
        }
        let mut class = ClassSet::of(set);
        let mut codes = 0;
        for mut string in strings {
            codes += string.len();
            if self.ignore_case {
                for code in &mut string {
                    *code = unicode::canonicalize(*code, true);
                }
            }
            class.strings.insert(string);
        }
        class.may_contain_strings = true;
        self.gain(class.set.ranges().len() + replaced + codes)?;
        Ok(class)
    }

    /// Takes the fuel of `count` ranges a set gained, or of as much other work.
    fn gain(&mut self, count: usize) -> Result<(), Failure> {
        Ok(charge_drawing(
            &mut self.budget.fuel,
            &mut self.refill,
            count as u64,
        )?)
    }

    /// The set of one character, or of a range, canonicalized when case is ignored. It costs
    /// a unit, and one more for each character its canonical form replaces.
    fn range(&mut self, first: u32, last: u32) -> Result<CharSet, Failure> {
        let mut set = CharSet::from_ranges([(first, last)]);
        let replaced = match self.ignore_case {
            true => set.canonicalize(self.unicode),
            false => 0,
        };
        self.gain(1 + replaced)?;
        Ok(set)
    }

    /// Adds what an atom stands for to the ranges a class is collected in.
    fn collect(&mut self, ranges: &mut Vec<(u32, u32)>, atom: Atom) -> Result<(), Failure> {
        match atom {
            Atom::Char(code) => ranges.extend_from_slice(self.range(code, code)?.ranges()),
            Atom::Set(class) => ranges.extend_from_slice(class.set.ranges()),
        }
        Ok(())
    }

    /// Reads a class, at its `[`.
    fn class(&mut self) -> Result<ClassSet, Failure> {
        let start = self.at;
        self.enter(CLASS_UNITS)?;
        self.at += 1;
        let negate = self.eat('^');
        let mut class = if self.unicode_sets {
            self.class_set()?
        } else {
            self.class_ranges()?
        };
        if !self.eat(']') {
            return fail_at("unterminated character class", start);
        }
        if negate {
            if class.may_contain_strings {
                return fail_at("a negated character class may not contain strings", start);
            }
            class.set.invert();
        }
        self.depth -= CLASS_UNITS;
        Ok(class)
    }

    /// Reads the contents of a class without `v`: characters, ranges and escapes. Their
    /// ranges are collected as they are read and put in order once.
    fn class_ranges(&mut self) -> Result<ClassSet, Failure> {
        let mut ranges = Vec::new();
        let atom = |parser: &mut Self| match parser.is('\\') {
            true => parser.escape(true),
            false => Ok(Atom::Char(parser.character(parser.unicode))),
        };
        while self.at < self.pattern.len() && !self.is(']') {
            let first = atom(self)?;
            if self.is('-') && self.unit(1).is_some_and(|unit| unit != u32::from(']')) {
                let dash = self.at;
                self.at += 1;
                match (&first, atom(self)?) {
                    (Atom::Char(low), Atom::Char(high)) => {
                        if *low > high {
                            return fail_at("range out of order in character class", dash);
                        }
                        ranges.extend_from_slice(self.range(*low, high)?.ranges());
                    }
                    _ if self.unicode => {
                        return fail_at("invalid character class range", dash);
                    }
                    // Outside Unicode mode a set is no end of a range: the two atoms and the
                    // hyphen are in the class, and what follows them starts anew.
                    (_, second) => {
                        for atom in [first, Atom::Char(u32::from('-')), second] {
                            self.collect(&mut ranges, atom)?;
                        }
                    }
                }
                continue;
            }
            self.collect(&mut ranges, first)?;
        }
        Ok(ClassSet::of(CharSet::from_ranges(ranges)))
    }

    /// Reads the contents of a class with `v`: a union of operands and ranges, or operands
    /// joined by `&&`, or by `--`.
    fn class_set(&mut self) -> Result<ClassSet, Failure> {
        if self.is(']') {
            return Ok(ClassSet::default());
        }
        let ahead =
            |parser: &Self, operator: char| parser.is(operator) && parser.is_at(1, operator);
        let (mut class, is_range) = self.class_set_item()?;
        let operator = ['&', '-']
            .into_iter()
            .find(|operator| ahead(self, *operator));
        let Some(operator) = operator else {
            // A union: the ranges are collected as they are read and put in order once.
            let mut ranges = class.set.ranges().to_vec();
            while self.at < self.pattern.len() && !self.is(']') {
                if ahead(self, '&') || ahead(self, '-') {
                    return self.fail("invalid set operation in character class");
                }
                let (item, _) = self.class_set_item()?;
                ranges.extend_from_slice(item.set.ranges());
                class.strings.extend(item.strings);
                class.may_contain_strings |= item.may_contain_strings;
            }
            class.set = CharSet::from_ranges(ranges);
            return Ok(class);
        };
        if is_range {
            return self.fail("invalid set operation in character class");
        }
        while self.at < self.pattern.len() && !self.is(']') {
            if !ahead(self, operator) || (operator == '&' && self.is_at(2, '&')) {
                return self.fail("invalid set operation in character class");
            }
            self.at += 2;
            let operand = match self.class_set_operand()? {
                Atom::Char(code) => ClassSet::of(self.range(code, code)?),
                Atom::Set(operand) => operand,
            };
            if operator == '&' {
                class.set.intersect(&operand.set);
                class
                    .strings
                    .retain(|string| operand.strings.contains(string));
                class.may_contain_strings &= operand.may_contain_strings;
            } else {
                class.set.subtract(&operand.set);
                class
                    .strings
                    .retain(|string| !operand.strings.contains(string));
            }
            // The next operation reads the whole result again.
            self.gain(class.held())?;
        }
        Ok(class)
    }

    /// Reads an operand of a `v` class or a range of two characters: what it holds, and
    /// whether it was a range.
    fn class_set_item(&mut self) -> Result<(ClassSet, bool), Failure> {
        let low = match self.class_set_operand()? {
            Atom::Set(class) => return Ok((class, false)),
            Atom::Char(low) => low,
        };
        if !self.is('-') || self.is_at(1, '-') {
            return Ok((ClassSet::of(self.range(low, low)?), false));
        }
        let dash = self.at;
        self.at += 1;
        match self.class_set_operand()? {
            Atom::Char(high) if low <= high => Ok((ClassSet::of(self.range(low, high)?), true)),
            Atom::Char(_) => fail_at("range out of order in character class", dash),
            Atom::Set(_) => fail_at("invalid character class range", dash),
        }
    }

    /// Reads one operand of a `v` class: a nested class, a set escape, strings, or a
    /// character.
    fn class_set_operand(&mut self) -> Result<Atom, Failure> {
        // Half of a surrogate pair is no character of the syntax.
        let unit = |offset: usize| {
            self.unit(offset)
                .map(|unit| char::from_u32(unit).unwrap_or('\u{FFFD}'))
        };
        match (unit(0), unit(1)) {
            (None, _) => self.fail("unterminated character class"),
            (Some('['), _) => {
                // The class this one is an operand of reads all it holds.
                let class = self.class()?;
                self.gain(class.held())?;
                Ok(Atom::Set(class))
            }
            (Some('\\'), Some('q')) => Ok(Atom::Set(self.class_strings()?)),
            (Some('\\'), Some('d' | 'D' | 's' | 'S' | 'w' | 'W' | 'p' | 'P')) => self.escape(true),
            _ => Ok(Atom::Char(self.class_set_character()?)),
        }
    }

    /// Reads one character of a `v` class, where the characters of the class's syntax and
    /// the doubled punctuators kept for operators must be escaped.
    fn class_set_character(&mut self) -> Result<u32, Failure> {
        let Some(unit) = self.unit(0) else {
            return self.fail("unterminated character class");
        };
        let character = char::from_u32(unit).unwrap_or('\u{FFFD}');
        if character == '\\' {
            return match self.unit(1).and_then(char::from_u32) {
                Some(punctuator) if "&-!#%,:;<=>@`~".contains(punctuator) => {
                    self.at += 2;
                    Ok(u32::from(punctuator))
                }
                _ => match self.escape(true)? {
                    Atom::Char(code) => Ok(code),
                    Atom::Set(_) => fail_at("invalid escape", self.at),
                },
            };
        }
        if "()[]{}/-|".contains(character) {
            return self.fail("invalid character in character class");
        }
        if "&!#$%*+,.:;<=>?@^`~".contains(character) && self.unit(1) == Some(unit) {
            return self.fail("invalid set operation in character class");
        }
        Ok(self.character(true))
    }

    /// Reads `\q{…}`, at its `\`: the strings between the bars.
    fn class_strings(&mut self) -> Result<ClassSet, Failure> {
        self.at += 2;
        if !self.eat('{') {
            return self.fail("invalid escape");
        }
        let mut class = ClassSet::default();
        let mut characters = Vec::new();
        loop {
            let mut string = Vec::new();
            while !self.is('|') && !self.is('}') {
                let code = self.class_set_character()?;
                string.push(if self.ignore_case {
                    unicode::canonicalize(code, true)
                } else {
                    code
                });
            }
            if string.len() == 1 {
                self.gain(1)?;
                characters.push((string[0], string[0]));
            } else {
                class.strings.insert(string);
                class.may_contain_strings = true;
            }
            if self.eat('}') {
                class.set = CharSet::from_ranges(characters);
                return Ok(class);
            }
            self.at += 1;
        }
    }
}

/// What `\d` and `\w` stand for: ranges in order, both ends inside.
const DIGITS: [(u32, u32); 1] = [(0x30, 0x39)];
const WORD_CHARACTERS: [(u32, u32); 4] = [(0x30, 0x39), (0x41, 0x5A), (0x5F, 0x5F), (0x61, 0x7A)];
