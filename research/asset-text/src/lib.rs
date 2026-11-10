//! The luna asset text format, as a document: sections (a `[kind name attr=value]` header and
//! its lines) and lines (`key = value`, a bare `key`, or `-key`), with the comments that precede
//! them. Scalars are kept as written; the writer fixes layout only (spacing, blank lines,
//! indentation, line breaks over 100 columns), which is what a save from data adds on top of
//! the values' own canonical forms.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// Comment lines before the header, without the `//`.
    pub comments: Vec<String>,
    pub kind: String,
    pub name: Option<String>,
    pub attrs: Vec<(String, Value)>,
    /// The comment after the header on its line.
    pub comment: Option<String>,
    pub lines: Vec<Line>,
    /// Comment lines after the last line of the file's last section.
    pub end_comments: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub comments: Vec<String>,
    /// `-key`: removes what the key names.
    pub removed: bool,
    pub key: String,
    pub value: Option<Value>,
    pub comment: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// A number with an optional unit, a word, a colour, a reference or inline bytes, as written.
    Atom(String),
    Str(String),
    /// A `"""` block; ends with a newline.
    Text(String),
    Tuple(Vec<Value>),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub line: usize,
    pub col: usize,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.message)
    }
}

/// Lines longer than this many characters break a bracketed value into one element per line.
pub const WIDTH: usize = 100;

/// Units a number may carry.
const UNITS: [&str; 17] = [
    "m", "cm", "mm", "km", "kg", "g", "s", "ms", "min", "rad", "deg", "turn", "px", "m/s", "rad/s",
    "deg/s", "%",
];

/// Crockford's base 32 in lower case: asset ids are 10 of these.
const ID_ALPHABET: &str = "0123456789abcdefghjkmnpqrstvwxyz";

pub fn parse(text: &str) -> Result<Document, Error> {
    let mut p = Parser {
        c: text.chars().collect(),
        i: 0,
    };
    let mut sections: Vec<Section> = Vec::new();
    let mut pending = Vec::new();
    loop {
        p.spaces();
        let Some(ch) = p.peek() else { break };
        if ch == '\n' || ch == '\r' {
            p.i += 1;
        } else if p.starts("//") {
            pending.push(p.comment());
            p.eol()?;
        } else if ch == '[' {
            let mut s = p.header()?;
            s.comments = std::mem::take(&mut pending);
            s.comment = p.trailing()?;
            sections.push(s);
        } else {
            let Some(s) = sections.last_mut() else {
                return Err(p.error(p.i, "a line before the first section header"));
            };
            let mut line = p.line()?;
            line.comments = std::mem::take(&mut pending);
            s.lines.push(line);
        }
    }
    match sections.last_mut() {
        Some(s) => s.end_comments = pending,
        None => return Err(p.error(p.i, "no section header")),
    }
    Ok(Document { sections })
}

pub fn write(doc: &Document) -> String {
    let mut out = String::new();
    for (i, s) in doc.sections.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        comments(&mut out, &s.comments);
        out.push('[');
        out.push_str(&s.kind);
        if let Some(n) = &s.name {
            out.push(' ');
            out.push_str(n);
        }
        for (k, v) in &s.attrs {
            out.push_str(&format!(" {k}={}", inline(v)));
        }
        out.push(']');
        end(&mut out, &s.comment);
        for l in &s.lines {
            comments(&mut out, &l.comments);
            let key = format!("{}{}", if l.removed { "-" } else { "" }, l.key);
            match &l.value {
                None => {
                    out.push_str(&key);
                    end(&mut out, &l.comment);
                }
                Some(Value::Text(t)) => {
                    out.push_str(&format!("{key} = \"\"\"\n"));
                    if let Some(body) = t.strip_suffix('\n') {
                        for line in body.split('\n') {
                            if !line.is_empty() {
                                out.push_str("    ");
                                out.push_str(line);
                            }
                            out.push('\n');
                        }
                    }
                    out.push_str("    \"\"\"");
                    end(&mut out, &l.comment);
                }
                Some(v) => {
                    let one = format!("{key} = {}", inline(v));
                    let len = one.chars().count()
                        + l.comment.as_ref().map_or(0, |c| c.chars().count() + 3);
                    match v {
                        Value::Tuple(xs) | Value::List(xs) if len > WIDTH && !xs.is_empty() => {
                            let (open, close) = brackets(v);
                            out.push_str(&format!("{key} = {open}\n"));
                            for x in xs {
                                out.push_str(&format!("    {},\n", inline(x)));
                            }
                            out.push(close);
                        }
                        Value::Map(kv) if len > WIDTH && !kv.is_empty() => {
                            out.push_str(&format!("{key} = {{\n"));
                            for (k, x) in kv {
                                out.push_str(&format!("    {k} = {},\n", inline(x)));
                            }
                            out.push('}');
                        }
                        _ => out.push_str(&one),
                    }
                    end(&mut out, &l.comment);
                }
            }
        }
        comments(&mut out, &s.end_comments);
    }
    out
}

fn comments(out: &mut String, cs: &[String]) {
    for c in cs {
        out.push_str("//");
        out.push_str(c);
        out.push('\n');
    }
}

fn end(out: &mut String, c: &Option<String>) {
    if let Some(c) = c {
        out.push_str(" //");
        out.push_str(c);
    }
    out.push('\n');
}

fn brackets(v: &Value) -> (char, char) {
    match v {
        Value::Tuple(_) => ('(', ')'),
        Value::Map(_) => ('{', '}'),
        _ => ('[', ']'),
    }
}

fn inline(v: &Value) -> String {
    match v {
        Value::Atom(a) => a.clone(),
        Value::Str(s) | Value::Text(s) => quote(s),
        Value::Tuple(xs) | Value::List(xs) => {
            let (open, close) = brackets(v);
            let items: Vec<String> = xs.iter().map(inline).collect();
            format!("{open}{}{close}", items.join(", "))
        }
        Value::Map(kv) => {
            let items: Vec<String> = kv
                .iter()
                .map(|(k, x)| format!("{k} = {}", inline(x)))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

fn quote(s: &str) -> String {
    let mut q = String::from('"');
    for ch in s.chars() {
        match ch {
            '"' => q.push_str("\\\""),
            '\\' => q.push_str("\\\\"),
            '\n' => q.push_str("\\n"),
            '\t' => q.push_str("\\t"),
            c if c.is_control() => q.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => q.push(c),
        }
    }
    q.push('"');
    q
}

struct Parser {
    c: Vec<char>,
    i: usize,
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn starts(&self, s: &str) -> bool {
        s.chars()
            .enumerate()
            .all(|(k, ch)| self.c.get(self.i + k) == Some(&ch))
    }

    fn error(&self, at: usize, message: impl Into<String>) -> Error {
        let before = &self.c[..at.min(self.c.len())];
        let line = before.iter().filter(|&&c| c == '\n').count() + 1;
        let col = before.iter().rev().take_while(|&&c| c != '\n').count() + 1;
        Error {
            line,
            col,
            message: message.into(),
        }
    }

    fn spaces(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.i += 1;
        }
    }

    /// Whitespace and newlines inside brackets; comments are not allowed there.
    fn gap(&mut self) -> Result<(), Error> {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.i += 1;
        }
        if self.starts("//") {
            return Err(self.error(self.i, "a comment inside a value"));
        }
        Ok(())
    }

    /// The text after `//` up to the end of the line, without trailing spaces.
    fn comment(&mut self) -> String {
        self.i += 2;
        let start = self.i;
        while !matches!(self.peek(), None | Some('\n')) {
            self.i += 1;
        }
        self.c[start..self.i]
            .iter()
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    fn eol(&mut self) -> Result<(), Error> {
        self.spaces();
        if self.peek() == Some('\r') {
            self.i += 1;
        }
        match self.peek() {
            None => Ok(()),
            Some('\n') => {
                self.i += 1;
                Ok(())
            }
            Some(_) => Err(self.error(self.i, "expected the end of the line")),
        }
    }

    /// An optional comment, then the end of the line.
    fn trailing(&mut self) -> Result<Option<String>, Error> {
        self.spaces();
        let c = self.starts("//").then(|| self.comment());
        self.eol()?;
        Ok(c)
    }

    fn word(&mut self, extra: char) -> String {
        let start = self.i;
        while self.peek().is_some_and(|c| word_char(c) || c == extra) {
            self.i += 1;
        }
        self.c[start..self.i].iter().collect()
    }

    fn header(&mut self) -> Result<Section, Error> {
        self.i += 1;
        self.spaces();
        let at = self.i;
        let kind = self.word('\0');
        if kind.is_empty() || !kind.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            return Err(self.error(at, "a section header starts with its kind"));
        }
        let mut s = Section {
            comments: Vec::new(),
            kind,
            name: None,
            attrs: Vec::new(),
            comment: None,
            lines: Vec::new(),
            end_comments: Vec::new(),
        };
        loop {
            self.spaces();
            let at = self.i;
            match self.peek() {
                Some(']') => {
                    self.i += 1;
                    return Ok(s);
                }
                None | Some('\n') => return Err(self.error(at, "unclosed `[`")),
                _ => {}
            }
            let token = self.word('/');
            if token.is_empty() {
                return Err(self.error(at, "expected a name or `key=value`"));
            }
            if self.peek() == Some('=') {
                self.i += 1;
                let v = self.value()?;
                s.attrs.push((token, v));
            } else if s.name.is_none() && s.attrs.is_empty() {
                s.name = Some(token);
            } else {
                return Err(self.error(at, "a section has one name, before its attributes"));
            }
        }
    }

    fn line(&mut self) -> Result<Line, Error> {
        let removed = self.peek() == Some('-');
        self.i += removed as usize;
        let at = self.i;
        let key = self.word('\0');
        if !key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            return Err(self.error(at, "expected a key"));
        }
        self.spaces();
        let value = if self.peek() == Some('=') && !removed {
            self.i += 1;
            self.spaces();
            Some(if self.starts("\"\"\"") {
                self.text()?
            } else {
                self.value()?
            })
        } else {
            None
        };
        let comment = self.trailing()?;
        Ok(Line {
            comments: Vec::new(),
            removed,
            key,
            value,
            comment,
        })
    }

    /// A `"""` block: the lines up to one holding only `"""`, whose indentation every line loses.
    fn text(&mut self) -> Result<Value, Error> {
        self.i += 3;
        self.eol()?;
        let mut lines: Vec<(usize, String)> = Vec::new();
        loop {
            if self.peek().is_none() {
                return Err(self.error(self.i, "unclosed `\"\"\"`"));
            }
            let start = self.i;
            while !matches!(self.peek(), None | Some('\n')) {
                self.i += 1;
            }
            let line: String = self.c[start..self.i].iter().collect();
            let line = line.trim_end_matches('\r').to_string();
            if line.trim() == "\"\"\"" {
                let indent = line.len() - line.trim_start().len();
                let mut out = String::new();
                for (at, l) in &lines {
                    if !l.trim().is_empty() {
                        if !l.starts_with(&line[..indent]) {
                            return Err(
                                self.error(*at, "a text line indented less than its `\"\"\"`")
                            );
                        }
                        out.push_str(&l[indent..]);
                    }
                    out.push('\n');
                }
                // Just after the closing quotes, for the trailing comment and the end of line.
                self.i = start + line.trim_end().chars().count();
                return Ok(Value::Text(out));
            }
            lines.push((start, line));
            if self.peek() == Some('\n') {
                self.i += 1;
            }
        }
    }

    fn string(&mut self) -> Result<String, Error> {
        let open = self.i;
        self.i += 1;
        let mut s = String::new();
        loop {
            match self.peek() {
                None | Some('\n') => return Err(self.error(open, "unclosed string")),
                Some('"') => {
                    self.i += 1;
                    return Ok(s);
                }
                Some('\\') => {
                    let at = self.i;
                    self.i += 1;
                    let e = self.peek();
                    self.i += 1;
                    match e {
                        Some('n') => s.push('\n'),
                        Some('t') => s.push('\t'),
                        Some('"') => s.push('"'),
                        Some('\\') => s.push('\\'),
                        Some('u') if self.peek() == Some('{') => {
                            let start = self.i + 1;
                            while !matches!(self.peek(), None | Some('}' | '\n')) {
                                self.i += 1;
                            }
                            let hex: String = self.c[start..self.i].iter().collect();
                            self.i += 1;
                            let ch = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
                            s.push(ch.ok_or_else(|| self.error(at, "bad `\\u{…}` escape"))?);
                        }
                        _ => return Err(self.error(at, "unknown escape")),
                    }
                }
                Some(c) => {
                    s.push(c);
                    self.i += 1;
                }
            }
        }
    }

    fn value(&mut self) -> Result<Value, Error> {
        let at = self.i;
        match self.peek() {
            Some('"') => return self.string().map(Value::Str),
            Some(open @ ('(' | '[' | '{')) => {
                let close = match open {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                };
                self.i += 1;
                let mut items = Vec::new();
                let mut entries = Vec::new();
                loop {
                    self.gap()?;
                    match self.peek() {
                        None => return Err(self.error(self.i, format!("unclosed `{open}`"))),
                        Some(c) if c == close => {
                            self.i += 1;
                            break;
                        }
                        _ => {}
                    }
                    if open == '{' {
                        let kat = self.i;
                        let k = self.word('\0');
                        if k.is_empty() {
                            return Err(self.error(kat, "expected a key"));
                        }
                        self.gap()?;
                        if self.peek() != Some('=') {
                            return Err(self.error(self.i, "expected `=`"));
                        }
                        self.i += 1;
                        self.gap()?;
                        entries.push((k, self.value()?));
                    } else {
                        items.push(self.value()?);
                    }
                    self.gap()?;
                    match self.peek() {
                        Some(',') => self.i += 1,
                        Some(c) if c == close => {}
                        _ => return Err(self.error(self.i, format!("expected `,` or `{close}`"))),
                    }
                }
                return Ok(match open {
                    '(' => Value::Tuple(items),
                    '[' => Value::List(items),
                    _ => Value::Map(entries),
                });
            }
            _ => {}
        }
        let mut a = String::new();
        loop {
            match self.peek() {
                Some('"') if a == "@" || a == "base64" => {
                    a.push_str(&quote(&self.string()?));
                }
                Some(c) if !c.is_whitespace() && !matches!(c, ',' | ')' | ']' | '}' | '"') => {
                    a.push(c);
                    self.i += 1;
                }
                _ => break,
            }
            if self.starts("//") {
                break;
            }
        }
        if !atom_ok(&a) {
            return Err(self.error(at, format!("`{a}` is no value")));
        }
        Ok(Value::Atom(a))
    }
}

fn atom_ok(a: &str) -> bool {
    let word = |s: &str| {
        s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && s.chars().all(word_char)
    };
    let path = |s: &str| {
        !s.is_empty()
            && s.split('/')
                .all(|seg| !seg.is_empty() && seg.chars().all(|c| word_char(c) && c != ':'))
    };
    if let Some(hex) = a.strip_prefix('#') {
        return matches!(hex.len(), 6 | 8)
            && hex
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
    }
    if let Some(r) = a.strip_prefix('&') {
        return path(r);
    }
    if let Some(r) = a.strip_prefix('@') {
        let (r, part) = r.split_once(':').map_or((r, None), |(r, p)| (r, Some(p)));
        let (p, id) = r.split_once('#').map_or((r, None), |(p, i)| (p, Some(i)));
        let p_ok = p.starts_with('"') || path(p) || (p.is_empty() && id.is_some());
        let id_ok = id.is_none_or(is_id);
        return p_ok && id_ok && part.is_none_or(path);
    }
    if a.starts_with("base64\"") {
        return true;
    }
    if word(a) || is_id(a) || (a.contains('/') && a.split('/').all(word)) {
        return true;
    }
    number(a)
}

fn is_id(a: &str) -> bool {
    a.chars().count() == 10 && a.chars().all(|c| ID_ALPHABET.contains(c))
}

fn number(a: &str) -> bool {
    let s = a.strip_prefix(['+', '-']).unwrap_or(a);
    if s == "inf" {
        return true;
    }
    let (digits, rest): (&str, &str) = if let Some(h) = s.strip_prefix("0x") {
        let n = h
            .find(|c: char| !(c.is_ascii_hexdigit() || c == '_'))
            .unwrap_or(h.len());
        (&h[..n], &h[n..])
    } else if let Some(b) = s.strip_prefix("0b") {
        let n = b
            .find(|c: char| !matches!(c, '0' | '1' | '_'))
            .unwrap_or(b.len());
        (&b[..n], &b[n..])
    } else {
        let b = s.as_bytes();
        let mut n = 0;
        let int = |n: &mut usize| {
            let s0 = *n;
            while *n < b.len() && (b[*n].is_ascii_digit() || (*n > s0 && b[*n] == b'_')) {
                *n += 1;
            }
            *n > s0
        };
        if !int(&mut n) {
            return false;
        }
        if n < b.len() && b[n] == b'.' {
            n += 1;
            if !int(&mut n) {
                return false;
            }
        }
        if n < b.len() && (b[n] == b'e' || b[n] == b'E') {
            n += 1;
            if n < b.len() && (b[n] == b'+' || b[n] == b'-') {
                n += 1;
            }
            if !int(&mut n) {
                return false;
            }
        }
        (&s[..n], &s[n..])
    };
    !digits.is_empty() && (rest.is_empty() || UNITS.contains(&rest))
}
