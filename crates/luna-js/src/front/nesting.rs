//! The bound on how deep oxc's parser recurses, which it does not bound itself. A source is
//! read as a lexer would before it is parsed, and refused where it could make the parser
//! recurse more than [`MAX_NESTING`] units deep.
//!
//! The count may only be too high, never too low. Every token that can make the parser
//! recurse adds a unit: a bracket for as long as it is open, and a prefix operator, an
//! assignment, `?`, `:`, `=>`, `**`, `...`, `new`, `function`, `class`, `extends`, `if`,
//! `else`, a loop's keyword or a label from where it is until the parser is certainly back
//! where it was: an expression's units go at a `,` or a `;`, a statement's at the end of the
//! statement unless an `else` or a do-while's `while` follows it. A statement ends at a `;`,
//! at a `}` that closes a block, and where a line break comes between what ends an
//! expression and what can only start a statement, which is where automatic semicolon
//! insertion ends one.
//!
//! Telling a regular expression from a division needs no parser in a valid program: the
//! token before a `/` decides, `)` by what its `(` followed and `}` by whether its `{` opened
//! a block. The one case a token cannot decide (`yield`, `await` and `of` are keywords in
//! some places and names in others) is refused when the two readings would see different
//! brackets, strings or comments: brackets that pair up are the same either way, and are
//! counted as the division would have them.

use super::{Goal, SyntaxError};

/// How many units deep the parser may recurse.
pub const MAX_NESTING: u32 = 1024;

/// What an open bracket is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The head of an `if`, a loop, a `with`, a `switch` or a `catch`.
    ControlParen,
    /// Any other `(`.
    Paren,
    Bracket,
    /// A block: a statement's, a function's or class's body that is a declaration, a
    /// method's, an arrow's.
    Block,
    /// An object literal, or the body of a function or class that is an expression.
    ExpressionBrace,
    /// A template literal's text.
    Template,
    /// A template literal's `${`.
    Substitution,
}

/// The units of the place the scan is at, kept by an open bracket for its outside.
#[derive(Clone, Copy, Default)]
struct Units {
    /// Of the statements open at this level.
    statement: u32,
    /// Of the expression open at this level.
    expression: u32,
    /// The `?` waiting for their `:`.
    questions: u32,
    /// Whether a `case` or `default` waits for its `:`.
    case: bool,
    /// Whether a `function` or `class` keyword at this level waits for its body: a block
    /// for a declaration, an expression's brace for an expression.
    body: Option<Kind>,
}

struct Level {
    kind: Kind,
    outside: Units,
}

/// What the token before is, for what comes after it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    /// The start of a statement: a `{` is a block, `function` a declaration, `/` a regular
    /// expression.
    Statement,
    /// The `}` that closed a block: as `Statement`, and what can only start a statement
    /// starts the next one.
    BlockEnd,
    /// An operator or anything else after which an expression starts: a `{` is an object
    /// literal, `function` an expression, `/` a regular expression.
    Operator,
    /// What ends an expression: a `/` divides, and a line break before what can only start
    /// a statement ends the statement.
    Operand,
    /// `yield`, `await` or `of`, keywords or names: a `/` is either.
    Either,
    /// `=>`: a `{` is the arrow's body.
    Arrow,
    /// A restricted production's keyword (`return`, `break`, `continue`): a line break after
    /// it ends the statement.
    Restricted,
}

/// Fails at the first place where `text` could make the parser recurse deeper than
/// [`MAX_NESTING`] units.
pub(super) fn check(text: &str, goal: Goal) -> Result<(), SyntaxError> {
    scan(text, goal).run()
}

/// The most units deep `text` could make the parser recurse, or why [`check`] refuses it.
pub(super) fn deepest(text: &str, goal: Goal) -> Result<u32, SyntaxError> {
    let mut scan = scan(text, goal);
    scan.run()?;
    Ok(scan.deepest)
}

fn scan(text: &str, goal: Goal) -> Scan<'_> {
    Scan {
        text,
        bytes: text.as_bytes(),
        at: 0,
        goal,
        levels: Vec::new(),
        outer: 0,
        units: Units::default(),
        before: Before::Statement,
        line_break: false,
        statement_ends: false,
        control_next: false,
        async_before: None,
        class_next: false,
        deepest: 0,
    }
}

struct Scan<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    goal: Goal,
    levels: Vec<Level>,
    /// The units of every open level's outside, and a unit for each open bracket.
    outer: u32,
    units: Units,
    before: Before,
    /// Whether a line break came since the token before.
    line_break: bool,
    /// Whether a `;` just ended a statement, whose units go unless `else` or `while` comes.
    statement_ends: bool,
    /// Whether the token before was `if`, a loop's, `with`, `switch` or `catch`, or `for`'s
    /// `await`: a `(` is a control head.
    control_next: bool,
    /// What came before an `async`, whose `function` it is.
    async_before: Option<Before>,
    /// Whether the token before was `class`: a `{` is its body.
    class_next: bool,
    /// The most units deep the scan has been.
    deepest: u32,
}

/// Reserved words after which an operand starts: none ends an expression.
const RESERVED: [&str; 31] = [
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "return",
    "switch",
    "throw",
    "try",
    "typeof",
    "var",
    "void",
    "while",
];

impl Scan<'_> {
    fn depth(&self) -> u32 {
        self.outer + self.units.statement + self.units.expression
    }

    fn too_deep(&self, at: usize) -> SyntaxError {
        SyntaxError::new("the source is nested too deeply", at as u32)
    }

    /// Adds a unit to the expression, or to the statement, at the token at `at`.
    fn unit(&mut self, statement: bool, at: usize) -> Result<(), SyntaxError> {
        match statement {
            true => self.units.statement += 1,
            false => self.units.expression += 1,
        }
        self.deepest = self.deepest.max(self.depth());
        match self.depth() > MAX_NESTING {
            true => Err(self.too_deep(at)),
            false => Ok(()),
        }
    }

    fn open(&mut self, kind: Kind, at: usize) -> Result<(), SyntaxError> {
        let outside = std::mem::take(&mut self.units);
        self.outer += 1 + outside.statement + outside.expression;
        self.levels.push(Level { kind, outside });
        self.deepest = self.deepest.max(self.outer);
        match self.outer > MAX_NESTING {
            true => Err(self.too_deep(at)),
            false => Ok(()),
        }
    }

    /// Closes the innermost bracket and returns what it was; a stray closing bracket is the
    /// parser's to report.
    fn close(&mut self) -> Option<Kind> {
        let level = self.levels.pop()?;
        self.outer -= 1 + level.outside.statement + level.outside.expression;
        self.units = level.outside;
        Some(level.kind)
    }

    fn kind(&self) -> Option<Kind> {
        self.levels.last().map(|level| level.kind)
    }

    /// Whether statements are what the scan is among: at the top or in braces.
    fn among_statements(&self) -> bool {
        matches!(
            self.kind(),
            None | Some(Kind::Block | Kind::ExpressionBrace)
        )
    }

    /// The end of a statement: its units and its expression's go.
    fn end_statement(&mut self) {
        let body = self.units.body;
        self.units = Units {
            body,
            ..Units::default()
        };
        self.before = Before::Statement;
    }

    fn end_expression(&mut self) {
        self.units.expression = 0;
        self.units.questions = 0;
    }

    fn byte(&self, at: usize) -> u8 {
        self.bytes.get(at).copied().unwrap_or(0)
    }

    /// The length of the line terminator at `at`, or 0.
    fn line_terminator(&self, at: usize) -> usize {
        match self.byte(at) {
            b'\n' | b'\r' => 1,
            // U+2028 and U+2029.
            0xE2 if self.byte(at + 1) == 0x80 && matches!(self.byte(at + 2), 0xA8 | 0xA9) => 3,
            _ => 0,
        }
    }

    /// Skips to the next line terminator.
    fn skip_line(&mut self) {
        while self.at < self.bytes.len() && self.line_terminator(self.at) == 0 {
            self.at += 1;
        }
    }

    /// The character at `at` when it is not ASCII.
    fn wide_char(&self, at: usize) -> Option<char> {
        let rest = self.text.get(at..)?;
        rest.chars().next().filter(|c| !c.is_ascii())
    }

    /// Skips white space, line terminators and comments; notes a line break.
    fn skip_trivia(&mut self) {
        loop {
            let at = self.at;
            let byte = self.byte(at);
            let breaks = self.line_terminator(at);
            if breaks > 0 {
                self.line_break = true;
                self.at += breaks;
                // An HTML-like closing comment starts a line in a script.
                let mut after = self.at;
                while matches!(self.byte(after), b' ' | b'\t') {
                    after += 1;
                }
                if self.goal == Goal::Script && self.bytes[after..].starts_with(b"-->") {
                    self.skip_line();
                }
            } else if matches!(byte, b' ' | b'\t' | 0x0B | 0x0C) {
                self.at += 1;
            } else if byte == b'/' && self.byte(at + 1) == b'/' {
                self.skip_line();
            } else if byte == b'/' && self.byte(at + 1) == b'*' {
                let end = self.text[at + 2..].find("*/");
                let end = end.map_or(self.bytes.len(), |end| at + 2 + end + 2);
                let comment = &self.text[at..end];
                if comment.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
                    self.line_break = true;
                }
                self.at = end;
            } else if (self.goal == Goal::Script && self.bytes[at..].starts_with(b"<!--"))
                || (at == 0 && self.bytes.starts_with(b"#!"))
            {
                // An HTML-like opening comment in a script, or a hashbang.
                self.skip_line();
            } else if let Some(c) = self.wide_char(at).filter(|c| is_space(*c)) {
                self.at += c.len_utf8();
            } else {
                return;
            }
        }
    }

    fn run(&mut self) -> Result<(), SyntaxError> {
        loop {
            if self.kind() == Some(Kind::Template) {
                self.template_text()?;
                continue;
            }
            self.line_break = false;
            self.skip_trivia();
            if self.at >= self.bytes.len() {
                return Ok(());
            }
            self.token()?;
        }
    }

    /// Reads a template's text up to its end or its next substitution.
    fn template_text(&mut self) -> Result<(), SyntaxError> {
        while self.at < self.bytes.len() {
            match self.byte(self.at) {
                b'\\' => self.at = self.after_escape(self.at),
                b'`' => {
                    self.at += 1;
                    self.close();
                    self.before = Before::Operand;
                    return Ok(());
                }
                b'$' if self.byte(self.at + 1) == b'{' => {
                    let at = self.at;
                    self.at += 2;
                    self.before = Before::Operator;
                    return self.open(Kind::Substitution, at);
                }
                _ => self.at += 1,
            }
        }
        self.close();
        Ok(())
    }

    /// Where what the backslash at `at` escapes ends.
    fn after_escape(&self, at: usize) -> usize {
        let escaped = self.text.get(at + 1..).and_then(|rest| rest.chars().next());
        (at + 1 + escaped.map_or(1, char::len_utf8)).min(self.bytes.len())
    }

    /// The word at `at`: an identifier or a reserved word.
    fn word(&mut self) -> &str {
        let start = self.at;
        loop {
            let byte = self.byte(self.at);
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'#') {
                self.at += 1;
            } else if byte == b'\\' {
                // A Unicode escape in a name.
                self.at = self.after_escape(self.at);
            } else if let Some(c) = self.wide_char(self.at).filter(|c| !is_space(*c)) {
                self.at += c.len_utf8();
            } else {
                break;
            }
        }
        &self.text[start..self.at]
    }

    /// Whether the word starts a statement and cannot go on an expression before it.
    fn starts_statement(word: &str) -> bool {
        !matches!(
            word,
            "in" | "instanceof" | "of" | "else" | "catch" | "finally"
        )
    }

    /// Reads the token at `self.at`.
    fn token(&mut self) -> Result<(), SyntaxError> {
        let at = self.at;
        let byte = self.byte(at);
        let word_start = byte.is_ascii_alphabetic()
            || matches!(byte, b'_' | b'$' | b'#' | b'\\')
            || self.wide_char(at).is_some();
        let word = if word_start {
            let word = self.word().to_string();
            self.at = at;
            Some(word)
        } else {
            None
        };
        // Where a statement may end before this token.
        let starts = match (&word, byte) {
            (Some(word), _) => Scan::starts_statement(word),
            (None, b'0'..=b'9' | b'\'' | b'"' | b'!' | b'~' | b'@') => true,
            (None, b'+' | b'-') => {
                self.byte(at + 1) == byte && self.line_break && self.before == Before::Operand
            }
            (None, b'.') => self.byte(at + 1).is_ascii_digit(),
            _ => false,
        };
        let keeps_statement = matches!(word.as_deref(), Some("else" | "while"));
        let ended = if self.statement_ends {
            self.statement_ends = false;
            true
        } else {
            let after_line = self.line_break
                && matches!(self.before, Before::Operand | Before::Restricted)
                && starts;
            let after_block = self.before == Before::BlockEnd && starts;
            self.among_statements() && (after_line || after_block)
        };
        if ended {
            if keeps_statement {
                self.end_expression();
                self.before = Before::Statement;
            } else {
                self.end_statement();
            }
        }
        if let Some(word) = word {
            return self.word_token(&word, at);
        }
        self.punctuation(at)
    }

    fn word_token(&mut self, word: &str, at: usize) -> Result<(), SyntaxError> {
        self.at = at + word.len();
        self.class_next = false;
        let before = self.before;
        let control = self.control_next;
        self.control_next = false;
        let operand = |scan: &mut Scan<'_>| {
            scan.before = Before::Operand;
            Ok(())
        };
        match word {
            "if" | "while" | "with" | "switch" | "catch" => {
                self.control_next = true;
                self.before = Before::Operator;
                if word != "switch" && word != "catch" {
                    self.unit(true, at)?;
                }
            }
            "for" => {
                self.control_next = true;
                self.before = Before::Operator;
                self.unit(true, at)?;
            }
            "await" if control => {
                // `for await (`.
                self.control_next = true;
            }
            "else" | "do" => {
                self.unit(true, at)?;
                self.before = Before::Statement;
            }
            "try" | "finally" => self.before = Before::Statement,
            "export" if self.goal == Goal::Module => self.before = Before::Statement,
            "default" if matches!(before, Before::Statement | Before::BlockEnd) => {
                // `export default`, or a switch's `default:`.
                self.units.case = true;
                self.before = Before::Statement;
            }
            "case" => {
                self.units.case = true;
                self.before = Before::Operator;
            }
            "function" | "class" => {
                let position = match (before, self.async_before) {
                    (Before::Operand, Some(async_before)) => async_before,
                    _ => before,
                };
                self.units.body = Some(match position {
                    Before::Statement | Before::BlockEnd => Kind::Block,
                    _ => Kind::ExpressionBrace,
                });
                self.unit(false, at)?;
                self.before = Before::Operator;
                self.class_next = word == "class";
                self.async_before = None;
                return Ok(());
            }
            "typeof" | "void" | "delete" | "new" | "extends" | "await" | "yield" => {
                self.unit(false, at)?;
                self.before = match word {
                    "await" | "yield" => Before::Either,
                    _ => Before::Operator,
                };
            }
            "return" | "break" | "continue" => self.before = Before::Restricted,
            "of" => self.before = Before::Either,
            "this" | "super" | "null" | "true" | "false" => return operand(self),
            "async" => {
                self.async_before = Some(before);
                return operand(self);
            }
            _ if RESERVED.contains(&word) => self.before = Before::Operator,
            _ => {
                // A name, or a label when a `:` follows at the start of a statement.
                self.async_before = None;
                return operand(self);
            }
        }
        self.async_before = None;
        Ok(())
    }

    fn punctuation(&mut self, at: usize) -> Result<(), SyntaxError> {
        let byte = self.byte(at);
        let next = self.byte(at + 1);
        let before = self.before;
        let control = std::mem::take(&mut self.control_next);
        let class = std::mem::take(&mut self.class_next);
        self.async_before = None;
        self.at = at + 1;
        match byte {
            b'0'..=b'9' => {
                self.number();
                self.before = Before::Operand;
            }
            b'.' if next.is_ascii_digit() => {
                self.number();
                self.before = Before::Operand;
            }
            b'.' if self.bytes[at..].starts_with(b"...") => {
                self.at = at + 3;
                self.unit(false, at)?;
                self.before = Before::Operator;
            }
            b'.' => self.before = Before::Operator,
            b'\'' | b'"' => {
                self.string(byte);
                self.before = Before::Operand;
            }
            b'`' => {
                self.open(Kind::Template, at)?;
            }
            b'(' => {
                let kind = if control {
                    Kind::ControlParen
                } else {
                    Kind::Paren
                };
                self.open(kind, at)?;
                self.before = Before::Operator;
            }
            b'[' => {
                self.open(Kind::Bracket, at)?;
                self.before = Before::Operator;
            }
            b'{' => {
                let body = self.units.body.take();
                let kind = match (body, before) {
                    // A function's body follows its parameters, a class's its name, its
                    // heritage or `class` itself, never `extends`.
                    (Some(kind), Before::Operand) => kind,
                    (Some(kind), _) if class => kind,
                    (body, Before::Operator | Before::Either | Before::Restricted) => {
                        self.units.body = body;
                        Kind::ExpressionBrace
                    }
                    (body, _) => {
                        self.units.body = body;
                        Kind::Block
                    }
                };
                self.open(kind, at)?;
                self.before = match kind {
                    Kind::ExpressionBrace => Before::Operator,
                    _ => Before::Statement,
                };
            }
            b')' => {
                self.before = match self.close() {
                    Some(Kind::ControlParen) => Before::Statement,
                    _ => Before::Operand,
                };
            }
            b']' => {
                self.close();
                self.before = Before::Operand;
            }
            b'}' => {
                self.before = match self.close() {
                    Some(Kind::Substitution) => {
                        // Back to the template's text.
                        self.levels.push(Level {
                            kind: Kind::Template,
                            outside: Units::default(),
                        });
                        self.outer += 1;
                        Before::Operand
                    }
                    Some(Kind::ExpressionBrace) => Before::Operand,
                    _ => Before::BlockEnd,
                };
            }
            b';' => {
                self.end_expression();
                if self.among_statements() {
                    self.statement_ends = true;
                    self.before = Before::Statement;
                } else {
                    self.before = Before::Operator;
                }
            }
            b',' => {
                self.end_expression();
                self.before = Before::Operator;
            }
            b'/' => return self.slash(at, before),
            b'?' if next == b'.' && !self.byte(at + 2).is_ascii_digit() => {
                self.at = at + 2;
                self.before = Before::Operator;
            }
            b'?' if next == b'?' => {
                self.at = at + 2;
                if self.byte(self.at) == b'=' {
                    self.at += 1;
                    self.unit(false, at)?;
                }
                self.before = Before::Operator;
            }
            b'?' => {
                self.units.questions += 1;
                self.unit(false, at)?;
                self.before = Before::Operator;
            }
            b':' => self.colon(at)?,
            b'=' if next == b'>' => {
                self.at = at + 2;
                self.unit(false, at)?;
                self.before = Before::Arrow;
            }
            b'=' if next == b'=' => {
                self.at = at + if self.byte(at + 2) == b'=' { 3 } else { 2 };
                self.before = Before::Operator;
            }
            b'=' => {
                self.unit(false, at)?;
                self.before = Before::Operator;
            }
            b'+' | b'-' if next == byte => {
                // `++` and `--`: after an operand on its line they end it, else they start
                // one.
                self.at = at + 2;
                if before == Before::Operand && !self.line_break {
                    self.before = Before::Operand;
                } else {
                    self.unit(false, at)?;
                    self.before = Before::Operator;
                }
            }
            b'+' | b'-' | b'!' | b'~' | b'*' | b'%' | b'<' | b'>' | b'&' | b'|' | b'^' => {
                self.operator(at, before)?;
            }
            b'@' => {
                self.unit(false, at)?;
                self.before = Before::Operator;
            }
            _ => self.before = Before::Operator,
        }
        Ok(())
    }

    /// An operator made of `+ - ! ~ * % < > & | ^` and a trailing `=`.
    fn operator(&mut self, at: usize, before: Before) -> Result<(), SyntaxError> {
        let byte = self.byte(at);
        let mut end = at + 1;
        while matches!(self.byte(end), b'*' | b'<' | b'>' | b'&' | b'|') && end - at < 3 {
            end += 1;
        }
        let assigns = self.byte(end) == b'=' && !matches!(self.byte(end + 1), b'=');
        let compares = self.byte(end) == b'=' && !assigns;
        if self.byte(end) == b'=' {
            end += 1;
        }
        if compares && self.byte(end) == b'=' {
            end += 1;
        }
        let text = &self.text[at..end];
        self.at = end;
        let prefix = matches!(byte, b'!' | b'~')
            || (matches!(byte, b'+' | b'-') && before != Before::Operand);
        let comparison = matches!(text, "<=" | ">=" | "!=" | "!==" | "==" | "===");
        if (assigns && !comparison) || prefix || text == "**" {
            self.unit(false, at)?;
        }
        self.before = Before::Operator;
        Ok(())
    }

    fn colon(&mut self, at: usize) -> Result<(), SyntaxError> {
        if self.units.questions > 0 {
            self.units.questions -= 1;
            self.unit(false, at)?;
            self.before = Before::Operator;
        } else if self.units.case {
            self.units.case = false;
            self.end_statement();
        } else if self.kind() == Some(Kind::ExpressionBrace) {
            // An object literal's property.
            self.unit(false, at)?;
            self.before = Before::Operator;
        } else {
            // A label.
            self.unit(true, at)?;
            self.before = Before::Statement;
        }
        Ok(())
    }

    fn number(&mut self) {
        while self.byte(self.at).is_ascii_alphanumeric()
            || matches!(self.byte(self.at), b'_' | b'.')
        {
            self.at += 1;
        }
    }

    fn string(&mut self, quote: u8) {
        while self.at < self.bytes.len() {
            let byte = self.byte(self.at);
            if byte == quote {
                self.at += 1;
                return;
            }
            if byte == b'\\' {
                // An escaped character, or a line continuation.
                self.at += 1;
                self.at += self.line_terminator(self.at).max(1);
                self.at = self.at.min(self.bytes.len());
                continue;
            }
            if self.line_terminator(self.at) > 0 {
                return;
            }
            self.at += 1;
        }
    }

    /// A `/` that is not a comment: a regular expression, or a division.
    fn slash(&mut self, at: usize, before: Before) -> Result<(), SyntaxError> {
        match before {
            Before::Operand => {
                // `/` or `/=`.
                if self.byte(self.at) == b'=' {
                    self.at += 1;
                    self.unit(false, at)?;
                }
                self.before = Before::Operator;
                Ok(())
            }
            Before::Either => {
                let end = self.regex_end(at);
                let read = &self.text[at + 1..end];
                // Read as a division, the brackets are the same brackets as long as they
                // pair up; quotes and comments would start what a regular expression has not.
                let mut open = Vec::new();
                let mut deepest = 0;
                let mut paired = true;
                for byte in read.bytes() {
                    match byte {
                        b'(' => open.push(b')'),
                        b'[' => open.push(b']'),
                        b'{' => open.push(b'}'),
                        b')' | b']' | b'}' => paired &= open.pop() == Some(byte),
                        _ => {}
                    }
                    deepest = deepest.max(open.len());
                }
                let differs = !paired
                    || !open.is_empty()
                    || read.contains(['\'', '"', '`'])
                    || read.contains("//")
                    || read.contains("/*");
                if differs {
                    return Err(SyntaxError::new(
                        "a '/' after yield, await or of that holds unpaired brackets, quotes \
                         or comments is not supported: put the expression in parentheses",
                        at as u32,
                    ));
                }
                // Read as a division, its brackets recurse.
                for _ in 0..deepest {
                    self.unit(false, at)?;
                }
                // Read as a division, its operators could recurse.
                for (offset, byte) in read.bytes().enumerate() {
                    if matches!(
                        byte,
                        b'=' | b'!' | b'~' | b'+' | b'-' | b'?' | b':' | b'*' | b'.'
                    ) {
                        self.unit(false, at + 1 + offset)?;
                    }
                }
                self.regex(at)
            }
            _ => self.regex(at),
        }
    }

    /// Where the regular expression that starts at `at` would end, its flags included: at
    /// its closing `/`, or at the end of its line when it has none.
    fn regex_end(&self, at: usize) -> usize {
        let mut end = at + 1;
        let mut class = false;
        while end < self.bytes.len() && self.line_terminator(end) == 0 {
            match self.byte(end) {
                b'\\' if self.line_terminator(end + 1) == 0 => end += 1,
                b'[' => class = true,
                b']' => class = false,
                b'/' if !class => {
                    end += 1;
                    while self.byte(end).is_ascii_alphanumeric() || self.byte(end) == b'$' {
                        end += 1;
                    }
                    return end;
                }
                _ => {}
            }
            end += 1;
        }
        end.min(self.bytes.len())
    }

    /// A regular expression: its groups, and with the `v` flag its classes in classes,
    /// recurse in oxc's parser of regular expressions, a unit each while they are open.
    fn regex(&mut self, at: usize) -> Result<(), SyntaxError> {
        let end = self.regex_end(at);
        let body_end = self.text[..end].rfind('/').filter(|slash| *slash > at);
        let flags = body_end.map_or("", |slash| &self.text[slash + 1..end]);
        let sets = flags.contains('v');
        let (base, mut groups, mut classes) = (self.depth(), 0u32, 0u32);
        let mut index = at + 1;
        while index < body_end.unwrap_or(end) {
            match self.byte(index) {
                b'\\' => index += 1,
                b'[' if classes == 0 || sets => classes += 1,
                b']' => classes = classes.saturating_sub(1),
                b'(' if classes == 0 => groups += 1,
                b')' if classes == 0 => groups = groups.saturating_sub(1),
                _ => {}
            }
            if base + groups + classes > MAX_NESTING {
                return Err(self.too_deep(index));
            }
            index += 1;
        }
        self.at = end;
        self.before = Before::Operand;
        Ok(())
    }
}

/// Whether `c`, not ASCII, is white space to JavaScript.
fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{FEFF}'
}
