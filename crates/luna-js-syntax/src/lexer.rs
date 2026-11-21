//! The lexer, after official QuickJS's `next_token`: the parser drives it, reading a `/` again
//! as a regular expression where it expects an operand and the text after a template's `}`
//! as the template's next part. A line break sets a flag on the next token. Strings and
//! templates are checked as they are read and cooked when asked.

use std::borrow::Cow;

use super::arena::{Arena, Budget, Vec};
use super::ident_tables::{ID_CONTINUE, ID_START};
use super::source::decode;
use super::{Error, Failure, Span, SyntaxError};

/// What a token is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Eof,
    /// An identifier, which may be a contextual keyword or, spelled with escapes, a
    /// reserved word.
    Ident,
    /// `#name`.
    PrivateName,
    Number,
    BigInt,
    String,
    /// A template's part: from its start or a `}` to a `${` or its end.
    Template,
    RegExp,
    // The reserved words, spelled without escapes.
    Break,
    Case,
    Catch,
    Class,
    Const,
    Continue,
    Debugger,
    Default,
    Delete,
    Do,
    Else,
    Enum,
    Export,
    Extends,
    False,
    Finally,
    For,
    Function,
    If,
    Import,
    In,
    Instanceof,
    New,
    Null,
    Return,
    Super,
    Switch,
    This,
    Throw,
    True,
    Try,
    Typeof,
    Var,
    Void,
    While,
    With,
    // Punctuators.
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Dot,
    Ellipsis,
    Semi,
    Comma,
    Lt,
    Gt,
    LtEq,
    GtEq,
    EqEq,
    NotEq,
    EqEqEq,
    NotEqEq,
    Plus,
    Minus,
    Star,
    Percent,
    StarStar,
    PlusPlus,
    MinusMinus,
    Shl,
    Shr,
    UShr,
    Amp,
    Pipe,
    Caret,
    Bang,
    Tilde,
    AmpAmp,
    PipePipe,
    QuestionQuestion,
    Question,
    QuestionDot,
    Colon,
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    PercentEq,
    StarStarEq,
    ShlEq,
    ShrEq,
    UShrEq,
    AmpEq,
    PipeEq,
    CaretEq,
    AmpAmpEq,
    PipePipeEq,
    QuestionQuestionEq,
    Arrow,
    Slash,
    SlashEq,
}

impl Kind {
    /// Whether this is a reserved word.
    pub(super) fn is_keyword(self) -> bool {
        (Kind::Break as u8..=Kind::With as u8).contains(&(self as u8))
    }

    /// Whether this is an assignment operator.
    pub(super) fn is_assign(self) -> bool {
        (Kind::Eq as u8..=Kind::QuestionQuestionEq as u8).contains(&(self as u8))
            || self == Kind::SlashEq
    }
}

/// The reserved words, each with its kind.
const KEYWORDS: [(&str, Kind); 36] = [
    ("break", Kind::Break),
    ("case", Kind::Case),
    ("catch", Kind::Catch),
    ("class", Kind::Class),
    ("const", Kind::Const),
    ("continue", Kind::Continue),
    ("debugger", Kind::Debugger),
    ("default", Kind::Default),
    ("delete", Kind::Delete),
    ("do", Kind::Do),
    ("else", Kind::Else),
    ("enum", Kind::Enum),
    ("export", Kind::Export),
    ("extends", Kind::Extends),
    ("false", Kind::False),
    ("finally", Kind::Finally),
    ("for", Kind::For),
    ("function", Kind::Function),
    ("if", Kind::If),
    ("import", Kind::Import),
    ("in", Kind::In),
    ("instanceof", Kind::Instanceof),
    ("new", Kind::New),
    ("null", Kind::Null),
    ("return", Kind::Return),
    ("super", Kind::Super),
    ("switch", Kind::Switch),
    ("this", Kind::This),
    ("throw", Kind::Throw),
    ("true", Kind::True),
    ("try", Kind::Try),
    ("typeof", Kind::Typeof),
    ("var", Kind::Var),
    ("void", Kind::Void),
    ("while", Kind::While),
    ("with", Kind::With),
];

/// The kind of the reserved word `name`, if it is one.
pub(super) fn keyword(name: &str) -> Option<Kind> {
    match name.len() {
        2..=10 => KEYWORDS
            .iter()
            .find(|(word, _)| *word == name)
            .map(|(_, kind)| *kind),
        _ => None,
    }
}

/// How a numeric literal is written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NumberBase {
    Decimal,
    Hex,
    Octal,
    Binary,
    /// Annex B's `010`, or a decimal with a leading zero such as `08`.
    LegacyOctal,
}

/// A token.
#[derive(Clone, Copy, Debug)]
pub(super) struct Token<'a> {
    pub kind: Kind,
    pub start: u32,
    pub end: u32,
    /// A line terminator is between this token and the one before.
    pub newline_before: bool,
    /// An identifier spelled with escapes, or a string with an escape or a line
    /// continuation.
    pub escaped: bool,
    /// A number or a string strict code refuses: a legacy octal literal or escape, a
    /// decimal with a leading zero, `\8` or `\9`.
    pub legacy_octal: bool,
    /// An identifier's or a private name's name (without its `#`).
    pub name: &'a str,
    /// A Number's value.
    pub number: f64,
    /// How a number is written.
    pub base: NumberBase,
    /// A template's part ends the template.
    pub tail: bool,
    /// A template's part cooks: every escape in it is valid.
    pub cooks: bool,
}

impl Token<'_> {
    pub(super) fn span(&self) -> Span {
        Span::new(self.start, self.end)
    }
}

const EMPTY: Token<'static> = Token {
    kind: Kind::Eof,
    start: 0,
    end: 0,
    newline_before: false,
    escaped: false,
    legacy_octal: false,
    name: "",
    number: 0.0,
    base: NumberBase::Decimal,
    tail: false,
    cooks: true,
};

#[cold]
#[inline(never)]
pub(super) fn error<T>(message: impl Into<String>, start: u32, end: u32) -> Result<T, Failure> {
    Err(Failure::new(Error::Syntax(SyntaxError {
        message: message.into(),
        span: Span::new(start, end),
    })))
}

/// `name`, cut to its first 64 characters for a message.
pub(super) fn shorten(name: &str) -> &str {
    match name.char_indices().nth(64) {
        Some((at, _)) => &name[..at],
        None => name,
    }
}

/// Whether `code` may start an identifier.
pub(super) fn is_id_start(code: u32) -> bool {
    match code {
        0..0x80 => {
            (code as u8).is_ascii_alphabetic() || code == u32::from(b'$') || code == u32::from(b'_')
        }
        _ => in_runs(&ID_START, code),
    }
}

/// Whether `code` may continue an identifier.
pub(super) fn is_id_continue(code: u32) -> bool {
    match code {
        0..0x80 => {
            (code as u8).is_ascii_alphanumeric()
                || code == u32::from(b'$')
                || code == u32::from(b'_')
        }
        0x200C | 0x200D => true,
        _ => in_runs(&ID_CONTINUE, code),
    }
}

fn in_runs(runs: &[(u32, u32)], code: u32) -> bool {
    let index = runs.partition_point(|(_, last)| *last < code);
    runs.get(index).is_some_and(|(first, _)| *first <= code)
}

/// Whether `code` is ECMAScript's WhiteSpace past ASCII.
fn is_space(code: u32) -> bool {
    matches!(
        code,
        0xA0 | 0xFEFF | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000
    )
}

fn hex(byte: u8) -> Option<u32> {
    (byte as char).to_digit(16)
}

/// Reads the escape after `\u` at `at` (the byte after the `u`): its code point and where it
/// ends, or `None` when it is malformed.
fn unicode_escape(text: &[u8], at: usize) -> Option<(u32, usize)> {
    match text.get(at) {
        Some(b'{') => {
            let mut code = 0u32;
            let mut at = at + 1;
            let first = at;
            while let Some(digit) = text.get(at).copied().and_then(hex) {
                code = code.checked_mul(16)? + digit;
                if code > 0x10FFFF {
                    return None;
                }
                at += 1;
            }
            (at > first && text.get(at) == Some(&b'}')).then_some((code, at + 1))
        }
        _ => {
            let mut code = 0;
            for i in 0..4 {
                code = code * 16 + text.get(at + i).copied().and_then(hex)?;
            }
            Some((code, at + 4))
        }
    }
}

/// A string's or a template's cooked value.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Cooked<'a> {
    /// The value has no lone surrogate.
    Utf8(Cow<'a, str>),
    /// The value's UTF-16 code units, at least one of them a lone surrogate.
    Units(std::vec::Vec<u16>),
}

impl Cooked<'_> {
    /// The value's UTF-16 code units.
    pub fn units(&self) -> std::vec::Vec<u16> {
        match self {
            Cooked::Utf8(text) => text.encode_utf16().collect(),
            Cooked::Units(units) => units.clone(),
        }
    }
}

/// Cooks `units` into a [`Cooked`].
fn cooked(units: std::vec::Vec<u16>) -> Cooked<'static> {
    match String::from_utf16(&units) {
        Ok(text) => Cooked::Utf8(Cow::Owned(text)),
        Err(_) => Cooked::Units(units),
    }
}

fn push_units(units: &mut std::vec::Vec<u16>, code: u32) {
    each_unit(code, &mut |unit| units.push(unit));
}

/// The UTF-16 code units of `code`.
fn each_unit(code: u32, emit: &mut dyn FnMut(u16)) {
    match code {
        0x10000.. => {
            let code = code - 0x10000;
            emit(0xD800 | (code >> 10) as u16);
            emit(0xDC00 | (code & 0x3FF) as u16);
        }
        _ => emit(code as u16),
    }
}

/// The value of a string literal whose text between the quotes is `raw`, which the lexer
/// has checked.
pub fn cook_string(raw: &[u8]) -> Cooked<'_> {
    if !raw.contains(&b'\\')
        && let Ok(text) = std::str::from_utf8(raw)
    {
        return Cooked::Utf8(Cow::Borrowed(text));
    }
    let units = cook(raw, false).unwrap_or_default();
    cooked(units)
}

/// The cooked value of a template's part whose text is `raw` (between its `` ` `` or `}`
/// and its `${` or `` ` ``), `None` when an escape in it is not valid; and its raw value,
/// with each line terminator sequence read as a line feed.
pub fn cook_template(raw: &[u8]) -> (Option<Cooked<'_>>, Cooked<'_>) {
    let plain = !raw.contains(&b'\\') && !raw.contains(&b'\r');
    if plain && let Ok(text) = std::str::from_utf8(raw) {
        let text = Cooked::Utf8(Cow::Borrowed(text));
        return (Some(text.clone()), text);
    }
    let mut units = std::vec::Vec::with_capacity(raw.len());
    let mut at = 0;
    while at < raw.len() {
        let (code, len) = decode(raw, at);
        at += len;
        match code {
            0x0D => {
                if raw.get(at) == Some(&b'\n') {
                    at += 1;
                }
                units.push(0x0A);
            }
            _ => push_units(&mut units, code),
        }
    }
    (cook(raw, true).map(cooked), cooked(units))
}

/// The code units of a string's or a template's text, `None` when an escape is not valid.
fn cook(raw: &[u8], template: bool) -> Option<std::vec::Vec<u16>> {
    let mut units = std::vec::Vec::with_capacity(raw.len());
    cook_each(raw, template, &mut |unit| units.push(unit))?;
    Some(units)
}

/// Whether the value of a string literal whose text between the quotes is `raw` is
/// well-formed Unicode: no lone surrogate.
pub(super) fn is_well_formed(raw: &[u8]) -> bool {
    let (mut high, mut lone) = (false, false);
    cook_each(raw, false, &mut |unit| {
        let low = (0xDC00..0xE000).contains(&unit);
        lone |= high != low;
        high = (0xD800..0xDC00).contains(&unit);
    });
    !lone && !high
}

/// Gives each code unit of a string's value, at most one a byte of `raw`.
pub(super) fn cook_string_units(raw: &[u8], emit: &mut dyn FnMut(u16)) {
    cook_each(raw, false, emit);
}

/// Gives each code unit of a string's or a template's text, `None` when an escape is not
/// valid.
fn cook_each(raw: &[u8], template: bool, emit: &mut dyn FnMut(u16)) -> Option<()> {
    let mut at = 0;
    while at < raw.len() {
        let (code, len) = decode(raw, at);
        at += len;
        match code {
            0x0D if template => {
                if raw.get(at) == Some(&b'\n') {
                    at += 1;
                }
                emit(0x0A);
            }
            0x5C => {
                let (code, len) = decode(raw, at);
                at += len;
                let value = match code {
                    0x62 => 0x08,
                    0x66 => 0x0C,
                    0x6E => 0x0A,
                    0x72 => 0x0D,
                    0x74 => 0x09,
                    0x76 => 0x0B,
                    0x0D => {
                        if raw.get(at) == Some(&b'\n') {
                            at += 1;
                        }
                        continue;
                    }
                    0x0A | 0x2028 | 0x2029 => continue,
                    0x78 => {
                        let high = raw.get(at).copied().and_then(hex)?;
                        let low = raw.get(at + 1).copied().and_then(hex)?;
                        at += 2;
                        high * 16 + low
                    }
                    0x75 => {
                        let (code, end) = unicode_escape(raw, at)?;
                        at = end;
                        code
                    }
                    0x30..=0x37 => {
                        let next_digit = raw.get(at).is_some_and(u8::is_ascii_digit);
                        if code == 0x30 && !next_digit {
                            0
                        } else if template {
                            return None;
                        } else {
                            // Annex B's legacy octal escape: up to three digits, at most
                            // 0o377.
                            let mut value = code - 0x30;
                            let most = if code <= 0x33 { 2 } else { 1 };
                            for _ in 0..most {
                                match raw.get(at) {
                                    Some(digit @ b'0'..=b'7') => {
                                        value = value * 8 + u32::from(digit - b'0');
                                        at += 1;
                                    }
                                    _ => break,
                                }
                            }
                            value
                        }
                    }
                    0x38 | 0x39 if template => return None,
                    other => other,
                };
                each_unit(value, emit);
            }
            _ => each_unit(code, emit),
        }
    }
    Some(())
}

/// Saved state, to read ahead and come back.
#[derive(Clone, Copy)]
pub(super) struct Mark<'a> {
    pos: usize,
    token: Token<'a>,
    prev_end: u32,
}

/// The lexer over one text.
pub(super) struct Lexer<'a> {
    text: &'a [u8],
    arena: &'a Arena,
    /// The next byte to read.
    pos: usize,
    /// The current token.
    pub token: Token<'a>,
    /// Where the token before the current one ended.
    pub prev_end: u32,
    /// Legacy octal literals and escapes are refused (strict code).
    pub strict: bool,
    /// HTML-like comments are comments (not in modules).
    pub html_comments: bool,
    /// The offsets where the lines after the first start.
    pub lines: Vec<'a, u32>,
    /// How far the text's bytes have been charged as work.
    charged: u32,
}

impl<'a> Lexer<'a> {
    pub(super) fn new(text: &'a [u8], arena: &'a Arena) -> Lexer<'a> {
        Lexer {
            text,
            arena,
            pos: 0,
            token: EMPTY,
            prev_end: 0,
            strict: false,
            html_comments: true,
            lines: arena.vec(),
            charged: 0,
        }
    }

    pub(super) fn text(&self) -> &'a [u8] {
        self.text
    }

    pub(super) fn mark(&self) -> Mark<'a> {
        Mark {
            pos: self.pos,
            token: self.token,
            prev_end: self.prev_end,
        }
    }

    pub(super) fn reset(&mut self, mark: Mark<'a>) {
        self.pos = mark.pos;
        self.token = mark.token;
        self.prev_end = mark.prev_end;
    }

    /// Where the next token's trivia starts.
    pub(super) fn position(&self) -> u32 {
        self.pos as u32
    }

    /// Reads the current token again, in the lexer's current mode.
    pub(super) fn relex(&mut self, budget: &mut dyn Budget) -> Result<(), Failure> {
        let start = self.token.start;
        let newline_before = self.token.newline_before;
        self.pos = start as usize;
        self.token = EMPTY;
        self.token.newline_before = newline_before;
        self.token.start = start;
        self.read_token(budget)?;
        self.token.end = self.pos as u32;
        self.charge(budget)
    }

    /// Skips a hashbang comment at the start of the text.
    pub(super) fn skip_hashbang(&mut self) {
        if self.text.starts_with(b"#!") {
            self.pos = 2;
            while self.pos < self.text.len() {
                let (code, len) = decode(self.text, self.pos);
                if matches!(code, 0x0A | 0x0D | 0x2028 | 0x2029) {
                    break;
                }
                self.pos += len;
            }
        }
    }

    fn byte(&self, at: usize) -> u8 {
        self.text.get(at).copied().unwrap_or(0)
    }

    /// Records that a line starts at `at`.
    fn line(&mut self, budget: &mut dyn Budget, at: usize) -> Result<(), Failure> {
        let at = at as u32;
        if self.lines.last().is_none_or(|last| *last < at) {
            self.arena.push(budget, &mut self.lines, at)?;
        }
        Ok(())
    }

    /// Reads the next token.
    pub(super) fn next(&mut self, budget: &mut dyn Budget) -> Result<(), Failure> {
        self.prev_end = self.token.end;
        self.token = EMPTY;
        let newline = self.skip_trivia(budget)?;
        self.token.newline_before = newline;
        self.token.start = self.pos as u32;
        self.read_token(budget)?;
        self.token.end = self.pos as u32;
        self.charge(budget)
    }

    /// Charges the bytes up to the current token's end.
    fn charge(&mut self, budget: &mut dyn Budget) -> Result<(), Failure> {
        if self.token.end > self.charged {
            budget.charge(u64::from(self.token.end - self.charged))?;
            self.charged = self.token.end;
        }
        Ok(())
    }

    /// The token after the current one, which stays current.
    pub(super) fn peek(&mut self, budget: &mut dyn Budget) -> Result<Token<'a>, Failure> {
        let mark = self.mark();
        let next = self.next(budget).map(|()| self.token);
        self.reset(mark);
        next
    }

    /// Skips white space and comments; whether a line terminator was among them.
    fn skip_trivia(&mut self, budget: &mut dyn Budget) -> Result<bool, Failure> {
        let mut newline = false;
        loop {
            let byte = self.byte(self.pos);
            match byte {
                b' ' | b'\t' | 0x0B | 0x0C => self.pos += 1,
                b'\n' => {
                    self.pos += 1;
                    newline = true;
                    self.line(budget, self.pos)?;
                }
                b'\r' => {
                    self.pos += 1;
                    if self.byte(self.pos) == b'\n' {
                        self.pos += 1;
                    }
                    newline = true;
                    self.line(budget, self.pos)?;
                }
                b'/' if self.byte(self.pos + 1) == b'/' => {
                    self.pos += 2;
                    self.skip_line_comment();
                }
                b'/' if self.byte(self.pos + 1) == b'*' => {
                    let start = self.pos;
                    self.pos += 2;
                    loop {
                        if self.pos >= self.text.len() {
                            return error(
                                "unexpected end of comment",
                                start as u32,
                                self.pos as u32,
                            );
                        }
                        let (code, len) = decode(self.text, self.pos);
                        self.pos += len;
                        match code {
                            0x2A if self.byte(self.pos) == b'/' => {
                                self.pos += 1;
                                break;
                            }
                            0x0D if self.byte(self.pos) == b'\n' => {}
                            0x0A | 0x0D | 0x2028 | 0x2029 => {
                                newline = true;
                                self.line(budget, self.pos)?;
                            }
                            _ => {}
                        }
                    }
                }
                b'<' if self.html_comments && self.text[self.pos..].starts_with(b"<!--") => {
                    self.pos += 4;
                    self.skip_line_comment();
                }
                b'-' if self.html_comments
                    && (newline || self.prev_end == 0)
                    && self.text[self.pos..].starts_with(b"-->") =>
                {
                    self.pos += 3;
                    self.skip_line_comment();
                }
                0x80.. => {
                    let (code, len) = decode(self.text, self.pos);
                    match code {
                        0x2028 | 0x2029 => {
                            self.pos += len;
                            newline = true;
                            self.line(budget, self.pos)?;
                        }
                        _ if is_space(code) => self.pos += len,
                        _ => return Ok(newline),
                    }
                }
                _ => return Ok(newline),
            }
        }
    }

    /// Skips to the end of the line, leaving its terminator.
    fn skip_line_comment(&mut self) {
        while self.pos < self.text.len() {
            let byte = self.text[self.pos];
            if byte == b'\n' || byte == b'\r' {
                return;
            }
            if byte >= 0x80 {
                let (code, len) = decode(self.text, self.pos);
                if code == 0x2028 || code == 0x2029 {
                    return;
                }
                self.pos += len;
            } else {
                self.pos += 1;
            }
        }
    }

    fn punct(&mut self, kind: Kind, len: usize) -> Result<(), Failure> {
        self.token.kind = kind;
        self.pos += len;
        Ok(())
    }

    fn read_token(&mut self, budget: &mut dyn Budget) -> Result<(), Failure> {
        let at = self.pos;
        if at >= self.text.len() {
            self.token.kind = Kind::Eof;
            return Ok(());
        }
        let byte = self.text[at];
        let next = self.byte(at + 1);
        let third = self.byte(at + 2);
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'$' | b'_' | b'\\' | 0x80.. => {
                self.read_identifier(budget, false)
            }
            b'#' => {
                self.pos += 1;
                let (code, _) = self.peek_code();
                if !(is_id_start(code) || code == u32::from(b'\\')) {
                    return error(
                        "invalid first character of private name",
                        at as u32,
                        self.pos as u32,
                    );
                }
                self.read_identifier(budget, true)?;
                self.token.kind = Kind::PrivateName;
                Ok(())
            }
            b'0'..=b'9' => self.read_number(),
            b'.' if next.is_ascii_digit() => self.read_number(),
            b'"' | b'\'' => self.read_string(budget, byte),
            b'`' => {
                self.pos += 1;
                self.read_template(budget)
            }
            b'{' => self.punct(Kind::LBrace, 1),
            b'}' => self.punct(Kind::RBrace, 1),
            b'(' => self.punct(Kind::LParen, 1),
            b')' => self.punct(Kind::RParen, 1),
            b'[' => self.punct(Kind::LBracket, 1),
            b']' => self.punct(Kind::RBracket, 1),
            b';' => self.punct(Kind::Semi, 1),
            b',' => self.punct(Kind::Comma, 1),
            b':' => self.punct(Kind::Colon, 1),
            b'~' => self.punct(Kind::Tilde, 1),
            b'.' => match (next, third) {
                (b'.', b'.') => self.punct(Kind::Ellipsis, 3),
                _ => self.punct(Kind::Dot, 1),
            },
            b'<' => match (next, third) {
                (b'<', b'=') => self.punct(Kind::ShlEq, 3),
                (b'<', _) => self.punct(Kind::Shl, 2),
                (b'=', _) => self.punct(Kind::LtEq, 2),
                _ => self.punct(Kind::Lt, 1),
            },
            b'>' => match (next, third, self.byte(at + 3)) {
                (b'>', b'>', b'=') => self.punct(Kind::UShrEq, 4),
                (b'>', b'>', _) => self.punct(Kind::UShr, 3),
                (b'>', b'=', _) => self.punct(Kind::ShrEq, 3),
                (b'>', _, _) => self.punct(Kind::Shr, 2),
                (b'=', _, _) => self.punct(Kind::GtEq, 2),
                _ => self.punct(Kind::Gt, 1),
            },
            b'=' => match (next, third) {
                (b'=', b'=') => self.punct(Kind::EqEqEq, 3),
                (b'=', _) => self.punct(Kind::EqEq, 2),
                (b'>', _) => self.punct(Kind::Arrow, 2),
                _ => self.punct(Kind::Eq, 1),
            },
            b'!' => match (next, third) {
                (b'=', b'=') => self.punct(Kind::NotEqEq, 3),
                (b'=', _) => self.punct(Kind::NotEq, 2),
                _ => self.punct(Kind::Bang, 1),
            },
            b'+' => match next {
                b'+' => self.punct(Kind::PlusPlus, 2),
                b'=' => self.punct(Kind::PlusEq, 2),
                _ => self.punct(Kind::Plus, 1),
            },
            b'-' => match next {
                b'-' => self.punct(Kind::MinusMinus, 2),
                b'=' => self.punct(Kind::MinusEq, 2),
                _ => self.punct(Kind::Minus, 1),
            },
            b'*' => match (next, third) {
                (b'*', b'=') => self.punct(Kind::StarStarEq, 3),
                (b'*', _) => self.punct(Kind::StarStar, 2),
                (b'=', _) => self.punct(Kind::StarEq, 2),
                _ => self.punct(Kind::Star, 1),
            },
            b'%' => match next {
                b'=' => self.punct(Kind::PercentEq, 2),
                _ => self.punct(Kind::Percent, 1),
            },
            b'&' => match (next, third) {
                (b'&', b'=') => self.punct(Kind::AmpAmpEq, 3),
                (b'&', _) => self.punct(Kind::AmpAmp, 2),
                (b'=', _) => self.punct(Kind::AmpEq, 2),
                _ => self.punct(Kind::Amp, 1),
            },
            b'|' => match (next, third) {
                (b'|', b'=') => self.punct(Kind::PipePipeEq, 3),
                (b'|', _) => self.punct(Kind::PipePipe, 2),
                (b'=', _) => self.punct(Kind::PipeEq, 2),
                _ => self.punct(Kind::Pipe, 1),
            },
            b'^' => match next {
                b'=' => self.punct(Kind::CaretEq, 2),
                _ => self.punct(Kind::Caret, 1),
            },
            b'?' => match (next, third) {
                (b'?', b'=') => self.punct(Kind::QuestionQuestionEq, 3),
                (b'?', _) => self.punct(Kind::QuestionQuestion, 2),
                (b'.', digit) if !digit.is_ascii_digit() => self.punct(Kind::QuestionDot, 2),
                _ => self.punct(Kind::Question, 1),
            },
            b'/' => match next {
                b'=' => self.punct(Kind::SlashEq, 2),
                _ => self.punct(Kind::Slash, 1),
            },
            _ => error("unexpected character", at as u32, at as u32 + 1),
        }
    }

    /// The code point at the current position, and its length; an escape counts as `\`.
    fn peek_code(&self) -> (u32, usize) {
        match self.pos < self.text.len() {
            true => decode(self.text, self.pos),
            false => (0, 0),
        }
    }

    /// Reads an identifier (or a private name's, after its `#`).
    fn read_identifier(&mut self, budget: &mut dyn Budget, private: bool) -> Result<(), Failure> {
        let start = self.pos;
        // ASCII without escapes, the common case.
        while self.pos < self.text.len() {
            let byte = self.text[self.pos];
            if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let tail = self.byte(self.pos);
        if tail != b'\\' && tail < 0x80 {
            let name = std::str::from_utf8(&self.text[start..self.pos]).unwrap_or_default();
            self.token.name = name;
            self.token.kind = match private {
                true => Kind::PrivateName,
                false => keyword(name).unwrap_or(Kind::Ident),
            };
            return Ok(());
        }
        let mut escaped = false;
        loop {
            if self.pos >= self.text.len() {
                break;
            }
            let first = self.pos == start;
            let at = self.pos;
            let code = if self.text[at] == b'\\' {
                if self.byte(at + 1) != b'u' {
                    return error("invalid escape in an identifier", at as u32, at as u32 + 1);
                }
                let Some((code, end)) = unicode_escape(self.text, at + 2) else {
                    return error("invalid Unicode escape", at as u32, at as u32 + 2);
                };
                let valid = match first {
                    true => is_id_start(code),
                    false => is_id_continue(code),
                };
                if !valid {
                    return error(
                        "invalid identifier character in an escape",
                        at as u32,
                        end as u32,
                    );
                }
                escaped = true;
                self.pos = end;
                code
            } else {
                let (code, len) = decode(self.text, at);
                let valid = match first {
                    true => is_id_start(code),
                    false => is_id_continue(code),
                };
                if !valid {
                    if first {
                        return error("unexpected character", at as u32, (at + len) as u32);
                    }
                    break;
                }
                self.pos += len;
                code
            };
            if char::from_u32(code).is_none() {
                return error(
                    "invalid identifier character in an escape",
                    at as u32,
                    self.pos as u32,
                );
            }
        }
        self.token.escaped = escaped;
        let name: &'a str = match escaped {
            true => self.cook_identifier(budget, start)?,
            false => std::str::from_utf8(&self.text[start..self.pos]).unwrap_or_default(),
        };
        self.token.name = name;
        self.token.kind = match (private, escaped) {
            (true, _) => Kind::PrivateName,
            (false, true) => Kind::Ident,
            (false, false) => keyword(name).unwrap_or(Kind::Ident),
        };
        Ok(())
    }

    /// The name of the identifier from `start` to here, which has escapes the lexer has
    /// checked, in the arena: no longer than its text.
    fn cook_identifier(
        &mut self,
        budget: &mut dyn Budget,
        start: usize,
    ) -> Result<&'a str, Failure> {
        let raw = &self.text[start..self.pos];
        let mut cooked = self.arena.vec::<u8>();
        self.arena.reserve(budget, &mut cooked, raw.len())?;
        let mut at = 0;
        while at < raw.len() {
            let code = match raw[at] {
                b'\\' => {
                    let (code, end) = unicode_escape(raw, at + 2).expect("a checked escape");
                    at = end;
                    code
                }
                _ => {
                    let (code, len) = decode(raw, at);
                    at += len;
                    code
                }
            };
            let char = char::from_u32(code).expect("a checked character");
            cooked.extend_from_slice(char.encode_utf8(&mut [0; 4]).as_bytes());
        }
        let cooked = bumpalo::collections::String::from_utf8(cooked);
        Ok(cooked.expect("an identifier's characters").into_bump_str())
    }

    /// Digits of `radix` with separators between them, from the current position: whether
    /// any were read.
    fn digits(&mut self, radix: u32) -> Result<bool, Failure> {
        let start = self.pos;
        let mut last_separator = false;
        while self.pos < self.text.len() {
            let byte = self.text[self.pos];
            if byte == b'_' {
                if self.pos == start || last_separator {
                    return error(
                        "invalid numeric separator",
                        self.pos as u32,
                        self.pos as u32 + 1,
                    );
                }
                last_separator = true;
            } else if (byte as char).is_digit(radix) {
                last_separator = false;
            } else {
                break;
            }
            self.pos += 1;
        }
        if last_separator {
            return error(
                "invalid numeric separator",
                self.pos as u32 - 1,
                self.pos as u32,
            );
        }
        Ok(self.pos > start)
    }

    fn read_number(&mut self) -> Result<(), Failure> {
        let start = self.pos;
        let first = self.text[start];
        let second = self.byte(start + 1).to_ascii_lowercase();
        let mut base = NumberBase::Decimal;
        let mut radix = 10;
        let mut digits_start = start;
        let mut bigint_allowed = true;
        if first == b'0' && matches!(second, b'x' | b'o' | b'b') {
            radix = match second {
                b'x' => 16,
                b'o' => 8,
                _ => 2,
            };
            base = match radix {
                16 => NumberBase::Hex,
                8 => NumberBase::Octal,
                _ => NumberBase::Binary,
            };
            self.pos += 2;
            digits_start = self.pos;
            if !self.digits(radix)? {
                return error("invalid number literal", start as u32, self.pos as u32);
            }
        } else if first == b'0' && (second.is_ascii_digit() || second == b'_') {
            if second == b'_' {
                return error(
                    "invalid numeric separator",
                    start as u32 + 1,
                    start as u32 + 2,
                );
            }
            // A legacy octal literal, or a decimal with a leading zero.
            self.pos += 1;
            let mut octal = true;
            while let Some(byte @ b'0'..=b'9') = self.text.get(self.pos) {
                octal &= *byte <= b'7';
                self.pos += 1;
            }
            if self.byte(self.pos) == b'_' {
                return error(
                    "invalid numeric separator",
                    self.pos as u32,
                    self.pos as u32 + 1,
                );
            }
            base = NumberBase::LegacyOctal;
            bigint_allowed = false;
            self.token.legacy_octal = true;
            if octal {
                radix = 8;
            } else {
                self.fraction_and_exponent()?;
            }
            if self.strict {
                return error(
                    "octal literals are not allowed in strict mode",
                    start as u32,
                    self.pos as u32,
                );
            }
        } else {
            if first != b'.' {
                self.digits(10)?;
            }
            bigint_allowed = self.fraction_and_exponent()?;
        }
        let mut kind = Kind::Number;
        if self.byte(self.pos) == b'n' {
            if !bigint_allowed {
                return error("invalid BigInt literal", start as u32, self.pos as u32 + 1);
            }
            self.pos += 1;
            kind = Kind::BigInt;
        }
        let (code, _) = self.peek_code();
        if is_id_start(code)
            || code == u32::from(b'\\')
            || (code < 0x80 && (code as u8).is_ascii_digit())
        {
            return error("invalid number literal", start as u32, self.pos as u32 + 1);
        }
        self.token.kind = kind;
        self.token.base = base;
        if kind == Kind::Number {
            self.token.number =
                luna_script_num::parse_literal(&self.text[digits_start..self.pos], radix);
        }
        Ok(())
    }

    /// A decimal's fraction and exponent, if any: whether it had neither.
    fn fraction_and_exponent(&mut self) -> Result<bool, Failure> {
        let mut integer = true;
        if self.byte(self.pos) == b'.' {
            integer = false;
            self.pos += 1;
            if self.byte(self.pos) == b'_' {
                return error(
                    "invalid numeric separator",
                    self.pos as u32,
                    self.pos as u32 + 1,
                );
            }
            self.digits(10)?;
        }
        if matches!(self.byte(self.pos), b'e' | b'E') {
            integer = false;
            self.pos += 1;
            if matches!(self.byte(self.pos), b'+' | b'-') {
                self.pos += 1;
            }
            if !self.digits(10)? {
                return error(
                    "invalid number literal",
                    self.pos as u32,
                    self.pos as u32 + 1,
                );
            }
        }
        Ok(integer)
    }

    fn read_string(&mut self, budget: &mut dyn Budget, quote: u8) -> Result<(), Failure> {
        let start = self.pos;
        self.pos += 1;
        loop {
            if self.pos >= self.text.len() {
                return error("unexpected end of string", start as u32, self.pos as u32);
            }
            let byte = self.text[self.pos];
            match byte {
                _ if byte == quote => {
                    self.pos += 1;
                    break;
                }
                b'\n' | b'\r' => {
                    return error("unexpected end of string", start as u32, self.pos as u32);
                }
                b'\\' => {
                    self.token.escaped = true;
                    let escape = self.pos;
                    self.pos += 1;
                    self.escape(budget, escape, false)?;
                }
                0x80.. => {
                    let (_, len) = decode(self.text, self.pos);
                    self.pos += len;
                }
                _ => self.pos += 1,
            }
        }
        self.token.kind = Kind::String;
        Ok(())
    }

    /// Checks the escape whose `\` is at `escape`, with the position after the `\`: in a
    /// template an invalid escape makes the part not cook; elsewhere it is an error.
    fn escape(
        &mut self,
        budget: &mut dyn Budget,
        escape: usize,
        template: bool,
    ) -> Result<(), Failure> {
        if self.pos >= self.text.len() {
            return error("unexpected end of string", escape as u32, self.pos as u32);
        }
        let (code, len) = decode(self.text, self.pos);
        self.pos += len;
        let invalid = |lexer: &mut Lexer, message: &str| -> Result<(), Failure> {
            match template {
                true => {
                    lexer.token.cooks = false;
                    Ok(())
                }
                false => error(message, escape as u32, lexer.pos as u32),
            }
        };
        match code {
            0x0D => {
                if self.byte(self.pos) == b'\n' {
                    self.pos += 1;
                }
                self.line(budget, self.pos)?;
            }
            0x0A | 0x2028 | 0x2029 => self.line(budget, self.pos)?,
            0x78 => {
                let valid =
                    (0..2).all(|i| self.text.get(self.pos + i).copied().and_then(hex).is_some());
                match valid {
                    true => self.pos += 2,
                    false => invalid(self, "malformed escape sequence in string literal")?,
                }
            }
            0x75 => match unicode_escape(self.text, self.pos) {
                Some((_, end)) => self.pos = end,
                None => invalid(self, "malformed escape sequence in string literal")?,
            },
            0x30..=0x39 => {
                let next_digit = self.byte(self.pos).is_ascii_digit();
                if code == 0x30 && !next_digit {
                    return Ok(());
                }
                if template {
                    return invalid(self, "");
                }
                self.token.legacy_octal = true;
                if self.strict {
                    let message = match code {
                        0x38 | 0x39 => "\\8 and \\9 are not allowed in strict mode",
                        _ => "octal escape sequences are not allowed in strict mode",
                    };
                    return error(message, escape as u32, self.pos as u32);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Reads a template's part from the current position, just after its `` ` `` or `}`.
    fn read_template(&mut self, budget: &mut dyn Budget) -> Result<(), Failure> {
        let start = self.pos.saturating_sub(1);
        self.token.kind = Kind::Template;
        loop {
            if self.pos >= self.text.len() {
                return error("unexpected end of template", start as u32, self.pos as u32);
            }
            let byte = self.text[self.pos];
            match byte {
                b'`' => {
                    self.pos += 1;
                    self.token.tail = true;
                    return Ok(());
                }
                b'$' if self.byte(self.pos + 1) == b'{' => {
                    self.pos += 2;
                    return Ok(());
                }
                b'\\' => {
                    let escape = self.pos;
                    self.pos += 1;
                    self.escape(budget, escape, true)?;
                }
                b'\n' => {
                    self.pos += 1;
                    self.line(budget, self.pos)?;
                }
                b'\r' => {
                    self.pos += 1;
                    if self.byte(self.pos) == b'\n' {
                        self.pos += 1;
                    }
                    self.line(budget, self.pos)?;
                }
                0x80.. => {
                    let (code, len) = decode(self.text, self.pos);
                    self.pos += len;
                    if code == 0x2028 || code == 0x2029 {
                        self.line(budget, self.pos)?;
                    }
                }
                _ => self.pos += 1,
            }
        }
    }

    /// Reads the current token, a `}`, again as the next part of a template.
    pub(super) fn reread_template(&mut self, budget: &mut dyn Budget) -> Result<(), Failure> {
        let start = self.token.start as usize;
        let newline_before = self.token.newline_before;
        self.token = EMPTY;
        self.token.newline_before = newline_before;
        self.token.start = start as u32;
        self.pos = start + 1;
        self.read_template(budget)?;
        self.token.end = self.pos as u32;
        self.charge(budget)
    }

    /// Reads the current token, a `/` or `/=`, again as a regular expression.
    pub(super) fn reread_regexp(&mut self, budget: &mut dyn Budget) -> Result<(), Failure> {
        let start = self.token.start as usize;
        let newline_before = self.token.newline_before;
        self.token = EMPTY;
        self.token.newline_before = newline_before;
        self.token.start = start as u32;
        self.token.kind = Kind::RegExp;
        self.pos = start + 1;
        let mut in_class = false;
        loop {
            if self.pos >= self.text.len() {
                return error("unexpected end of regexp", start as u32, self.pos as u32);
            }
            let (code, len) = decode(self.text, self.pos);
            match code {
                0x0A | 0x0D | 0x2028 | 0x2029 => {
                    return error(
                        "unexpected line terminator in regexp",
                        start as u32,
                        self.pos as u32,
                    );
                }
                0x2F if !in_class => {
                    self.pos += 1;
                    break;
                }
                0x5B => in_class = true,
                0x5D => in_class = false,
                0x5C => {
                    self.pos += 1;
                    if self.pos >= self.text.len() {
                        return error("unexpected end of regexp", start as u32, self.pos as u32);
                    }
                    let (code, len) = decode(self.text, self.pos);
                    if matches!(code, 0x0A | 0x0D | 0x2028 | 0x2029) {
                        return error(
                            "unexpected line terminator in regexp",
                            start as u32,
                            self.pos as u32,
                        );
                    }
                    self.pos += len;
                    continue;
                }
                _ => {}
            }
            self.pos += len;
        }
        let flags = self.pos;
        let mut seen = 0u32;
        while self.pos < self.text.len() {
            let (code, len) = decode(self.text, self.pos);
            if code == u32::from(b'\\') {
                return error(
                    "invalid regular expression flags",
                    flags as u32,
                    self.pos as u32 + 1,
                );
            }
            if !is_id_continue(code) {
                break;
            }
            let bit = match code as u8 {
                _ if code >= 0x80 => None,
                b'd' => Some(0),
                b'g' => Some(1),
                b'i' => Some(2),
                b'm' => Some(3),
                b's' => Some(4),
                b'u' => Some(5),
                b'v' => Some(6),
                b'y' => Some(7),
                _ => None,
            };
            match bit {
                Some(bit) if seen & (1 << bit) == 0 => seen |= 1 << bit,
                _ => {
                    return error(
                        "invalid regular expression flags",
                        flags as u32,
                        (self.pos + len) as u32,
                    );
                }
            }
            self.pos += len;
        }
        self.token.end = self.pos as u32;
        self.charge(budget)
    }
}
