//! The parser: a `.luna` text into a document, over its bytes.

use crate::value::{
    base64_decode, is_bare_asset_path, is_id, is_path, is_unit, is_word, word_byte,
};
use crate::{Document, Error, Line, Op, Section, Span, Value};

const ID_MESSAGE: &str =
    "an asset id is 10 characters of `0-9` and `a-z` without `i`, `l`, `o`, `u`";

pub fn parse(text: &str) -> Result<Document, Error> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lf;
    let text = if text.contains('\r') {
        lf = text.replace("\r\n", "\n");
        lf.as_str()
    } else {
        text
    };
    let mut p = Parser::new(text);
    let mut sections: Vec<Section> = Vec::new();
    let mut pending = Vec::new();
    loop {
        p.spaces();
        match p.peek() {
            None => break,
            Some(b'\n') => p.newline(),
            Some(b'/') if p.starts(b"//") => {
                pending.push(p.comment());
                p.eol()?;
            }
            Some(b'[') => {
                let mut s = p.header()?;
                if sections.is_empty() {
                    check_format(&s)?;
                }
                s.comments = std::mem::take(&mut pending);
                s.comment = p.trailing()?;
                sections.push(s);
            }
            Some(_) => {
                let Some(s) = sections.last_mut() else {
                    return Err(p.error(p.i, "a line before the first section header"));
                };
                let mut line = p.line()?;
                line.comments = std::mem::take(&mut pending);
                s.lines.push(line);
            }
        }
    }
    match sections.last_mut() {
        Some(s) => s.end_comments = pending,
        None => return Err(p.error(p.i, "no section header")),
    }
    Ok(Document { sections })
}

pub(crate) fn parse_value(text: &str) -> Result<Value, Error> {
    let mut p = Parser::new(text);
    p.gap()?;
    let v = p.value()?;
    p.gap()?;
    if p.i < p.b.len() {
        return Err(p.error(p.i, "expected the end of the value"));
    }
    Ok(v)
}

fn check_format(s: &Section) -> Result<(), Error> {
    match s.attrs.iter().find(|a| a.0 == "format").map(|a| &a.1) {
        None | Some(Value::Int(1)) => Ok(()),
        Some(Value::Int(n)) => Err(Error::new(
            s.span,
            format!("format version {n} is not known; this reader reads version 1"),
        )),
        Some(_) => Err(Error::new(s.span, "`format=` takes a version number")),
    }
}

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    line: u32,
    line_start: usize,
}

impl<'a> Parser<'a> {
    fn new(s: &'a str) -> Self {
        Parser {
            s,
            b: s.as_bytes(),
            i: 0,
            line: 1,
            line_start: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn starts(&self, p: &[u8]) -> bool {
        self.b[self.i..].starts_with(p)
    }

    fn here(&self) -> Span {
        Span {
            line: self.line,
            col: self.s[self.line_start..self.i].chars().count() as u32 + 1,
        }
    }

    fn error(&self, at: usize, message: impl Into<String>) -> Error {
        let before = &self.b[..at];
        let line = before.iter().filter(|&&c| c == b'\n').count() + 1;
        let start = before
            .iter()
            .rposition(|&c| c == b'\n')
            .map_or(0, |n| n + 1);
        let col = self
            .s
            .get(start..at)
            .map_or(at - start, |t| t.chars().count())
            + 1;
        Error::new(
            Span {
                line: line as u32,
                col: col as u32,
            },
            message,
        )
    }

    fn spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.i += 1;
        }
    }

    fn newline(&mut self) {
        self.i += 1;
        self.line += 1;
        self.line_start = self.i;
    }

    /// Whitespace and newlines inside brackets; comments are not allowed there.
    fn gap(&mut self) -> Result<(), Error> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t') => self.i += 1,
                Some(b'\n') => self.newline(),
                _ => break,
            }
        }
        if self.starts(b"//") {
            return Err(self.error(self.i, "a comment inside a value"));
        }
        Ok(())
    }

    /// The text after `//` up to the end of the line, without trailing spaces.
    fn comment(&mut self) -> String {
        self.i += 2;
        let start = self.i;
        while !matches!(self.peek(), None | Some(b'\n')) {
            self.i += 1;
        }
        self.s[start..self.i].trim_end().to_string()
    }

    fn eol(&mut self) -> Result<(), Error> {
        self.spaces();
        match self.peek() {
            None => Ok(()),
            Some(b'\n') => {
                self.newline();
                Ok(())
            }
            Some(_) => Err(self.error(self.i, "expected the end of the line")),
        }
    }

    /// An optional comment, then the end of the line.
    fn trailing(&mut self) -> Result<Option<String>, Error> {
        self.spaces();
        let c = self.starts(b"//").then(|| self.comment());
        self.eol()?;
        Ok(c)
    }

    /// The bytes up to whitespace, a bracket, a comma, a quote, `=` or `//`.
    fn token(&mut self) -> &'a str {
        let start = self.i;
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() || b",()[]{}\"=".contains(&c) || self.starts(b"//") {
                break;
            }
            self.i += 1;
        }
        &self.s[start..self.i]
    }

    fn header(&mut self) -> Result<Section, Error> {
        let span = self.here();
        self.i += 1;
        self.spaces();
        let at = self.i;
        let kind = self.token();
        if kind.is_empty() || !kind.bytes().all(|c| c.is_ascii_lowercase() || c == b'_') {
            return Err(self.error(
                at,
                "a section header starts with its kind, a lower-case word",
            ));
        }
        let mut s = Section {
            kind: kind.to_string(),
            span,
            ..Section::default()
        };
        loop {
            self.spaces();
            let at = self.i;
            match self.peek() {
                Some(b']') => {
                    self.i += 1;
                    return Ok(s);
                }
                None | Some(b'\n') => return Err(self.error(at, "unclosed `[`")),
                _ => {}
            }
            let token = self.token();
            if self.peek() == Some(b'=') {
                if !is_word(token) {
                    return Err(self.error(at, "expected an attribute name"));
                }
                self.i += 1;
                let v = if token == "id" {
                    self.id()?
                } else {
                    self.value()?
                };
                s.attrs.push((token.to_string(), v));
            } else if token.is_empty() {
                return Err(self.error(at, "expected a name or `key=value`"));
            } else if !is_path(token) {
                return Err(self.error(at, format!("`{token}` is not a name")));
            } else if !s.attrs.is_empty() || (s.name.is_some() && s.kind != "when") {
                return Err(self.error(at, "a section has one name, before its attributes"));
            } else {
                match &mut s.name {
                    Some(n) => {
                        n.push(' ');
                        n.push_str(token);
                    }
                    None => s.name = Some(token.to_string()),
                }
            }
        }
    }

    fn id(&mut self) -> Result<Value, Error> {
        let at = self.i;
        let t = self.token();
        if !is_id(t) {
            return Err(self.error(at, ID_MESSAGE));
        }
        Ok(Value::Word(t.to_string()))
    }

    fn line(&mut self) -> Result<Line, Error> {
        let span = self.here();
        let remove = self.peek() == Some(b'-');
        self.i += remove as usize;
        let at = self.i;
        let key = self.token();
        if !is_word(key) {
            return Err(self.error(at, "expected a key"));
        }
        self.spaces();
        let op = if remove {
            Op::Remove
        } else if self.peek() == Some(b'=') {
            self.i += 1;
            self.spaces();
            Op::Set(if self.starts(b"\"\"\"") {
                self.text()?
            } else {
                self.value()?
            })
        } else {
            Op::Add
        };
        let comment = self.trailing()?;
        Ok(Line {
            comments: Vec::new(),
            key: key.to_string(),
            op,
            comment,
            span,
        })
    }

    /// A `"""` block: the lines up to one holding only `"""`, whose indentation every line loses.
    fn text(&mut self) -> Result<Value, Error> {
        self.i += 3;
        self.eol()?;
        let mut lines: Vec<(usize, &str)> = Vec::new();
        loop {
            if self.peek().is_none() {
                return Err(self.error(self.i, "unclosed `\"\"\"`"));
            }
            let start = self.i;
            while !matches!(self.peek(), None | Some(b'\n')) {
                self.i += 1;
            }
            let line = &self.s[start..self.i];
            let body = line.trim_start_matches([' ', '\t']);
            if let Some(after) = body.strip_prefix("\"\"\"")
                && (after.trim().is_empty() || after.trim_start().starts_with("//"))
            {
                let indent = &line[..line.len() - body.len()];
                let mut out = String::new();
                for &(at, l) in &lines {
                    if !l.trim().is_empty() {
                        let Some(rest) = l.strip_prefix(indent) else {
                            return Err(self
                                .error(at, "a text line indented less than its closing `\"\"\"`"));
                        };
                        out.push_str(rest);
                    }
                    out.push('\n');
                }
                // Just after the closing quotes, for the trailing comment and the end of line.
                self.i = start + indent.len() + 3;
                return Ok(Value::Text(out));
            }
            lines.push((start, line));
            if self.peek() == Some(b'\n') {
                self.newline();
            }
        }
    }

    fn string(&mut self) -> Result<String, Error> {
        let open = self.i;
        self.i += 1;
        let mut out = String::new();
        let mut start = self.i;
        loop {
            match self.peek() {
                None | Some(b'\n') => return Err(self.error(open, "unclosed string")),
                Some(b'"') => {
                    out.push_str(&self.s[start..self.i]);
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    out.push_str(&self.s[start..self.i]);
                    let at = self.i;
                    self.i += 2;
                    let ch = match self.b.get(at + 1) {
                        Some(b'n') => Some('\n'),
                        Some(b't') => Some('\t'),
                        Some(b'"') => Some('"'),
                        Some(b'\\') => Some('\\'),
                        Some(b'u') if self.peek() == Some(b'{') => {
                            let hex = self.i + 1;
                            let end = self.b[hex..]
                                .iter()
                                .position(|c| !c.is_ascii_hexdigit())
                                .map_or(self.b.len(), |n| hex + n);
                            self.i = end + 1;
                            (self.b.get(end) == Some(&b'}'))
                                .then(|| u32::from_str_radix(&self.s[hex..end], 16).ok())
                                .flatten()
                                .and_then(char::from_u32)
                        }
                        _ => return Err(self.error(at, "unknown escape")),
                    };
                    out.push(ch.ok_or_else(|| {
                        self.error(at, "a `\\u{…}` escape names a character in hex")
                    })?);
                    start = self.i;
                }
                Some(_) => self.i += 1,
            }
        }
    }

    fn value(&mut self) -> Result<Value, Error> {
        let at = self.i;
        match self.peek() {
            Some(b'"') => Ok(Value::Str(self.string()?)),
            Some(b'(') => Ok(Value::Tuple(self.items(b')')?)),
            Some(b'[') => Ok(Value::List(self.items(b']')?)),
            Some(b'{') => self.map(),
            Some(b'#') => {
                self.i += 1;
                color(self.token())
                    .ok_or_else(|| self.error(at, "a colour is `#rrggbb` or `#rrggbbaa`"))
            }
            Some(b'&') => {
                self.i += 1;
                let t = self.token();
                if !is_path(t) {
                    return Err(self.error(at, "`&` is followed by a local name or name path"));
                }
                Ok(Value::Local(t.to_string()))
            }
            Some(b'@') => self.asset(),
            _ => {
                let t = self.token();
                if t == "base64" && self.peek() == Some(b'"') {
                    let s = self.string()?;
                    return base64_decode(&s)
                        .map(Value::Bytes)
                        .ok_or_else(|| self.error(at, "bad base64"));
                }
                scalar(t).ok_or_else(|| {
                    self.error(
                        at,
                        if t.is_empty() {
                            "expected a value".to_string()
                        } else {
                            format!("`{t}` is not a value")
                        },
                    )
                })
            }
        }
    }

    fn items(&mut self, close: u8) -> Result<Vec<Value>, Error> {
        let open = self.i;
        self.i += 1;
        let mut items = Vec::new();
        loop {
            self.gap()?;
            match self.peek() {
                None => {
                    return Err(self.error(open, format!("unclosed `{}`", self.b[open] as char)));
                }
                Some(c) if c == close => {
                    self.i += 1;
                    return Ok(items);
                }
                _ => {}
            }
            items.push(self.value()?);
            self.after_item(open, close)?;
        }
    }

    fn map(&mut self) -> Result<Value, Error> {
        let open = self.i;
        self.i += 1;
        let mut entries = Vec::new();
        loop {
            self.gap()?;
            match self.peek() {
                None => return Err(self.error(open, "unclosed `{`")),
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Value::Map(entries));
                }
                _ => {}
            }
            let at = self.i;
            let k = self.token();
            if !is_word(k) {
                return Err(self.error(at, "expected a key"));
            }
            self.gap()?;
            if self.peek() != Some(b'=') {
                return Err(self.error(self.i, "expected `=`"));
            }
            self.i += 1;
            self.gap()?;
            entries.push((k.to_string(), self.value()?));
            self.after_item(open, b'}')?;
        }
    }

    /// After an element of a bracketed value: `,` or the closing bracket.
    fn after_item(&mut self, open: usize, close: u8) -> Result<(), Error> {
        self.gap()?;
        match self.peek() {
            Some(b',') => self.i += 1,
            Some(c) if c == close => {}
            None => return Err(self.error(open, format!("unclosed `{}`", self.b[open] as char))),
            _ => return Err(self.error(self.i, format!("expected `,` or `{}`", close as char))),
        }
        Ok(())
    }

    fn asset(&mut self) -> Result<Value, Error> {
        let at = self.i;
        self.i += 1;
        let path = if self.peek() == Some(b'"') {
            self.string()?
        } else {
            let start = self.i;
            while self.peek().is_some_and(|c| word_byte(c) || c == b'/') {
                self.i += 1;
            }
            let p = &self.s[start..self.i];
            if !is_bare_asset_path(p) {
                return Err(self.error(at, "`@` is followed by an asset path"));
            }
            p.to_string()
        };
        let id = if self.peek() == Some(b'#') {
            self.i += 1;
            let start = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_alphanumeric()) {
                self.i += 1;
            }
            let id = &self.s[start..self.i];
            if !is_id(id) {
                return Err(self.error(start, ID_MESSAGE));
            }
            Some(id.to_string())
        } else {
            None
        };
        let part = if self.peek() == Some(b':') {
            self.i += 1;
            let start = self.i;
            let t = self.token();
            if !is_path(t) {
                return Err(self.error(start, "`:` is followed by a part's name path"));
            }
            Some(t.to_string())
        } else {
            None
        };
        if let Some(c) = self.peek()
            && !(c.is_ascii_whitespace() || b",)]}".contains(&c) || self.starts(b"//"))
        {
            return Err(self.error(
                self.i,
                format!("unexpected `{}` in an asset reference", c as char),
            ));
        }
        Ok(Value::Asset { path, id, part })
    }
}

fn color(hex: &str) -> Option<Value> {
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut c = [0, 0, 0, 255];
    for (ch, k) in c.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *ch = u8::from_str_radix(std::str::from_utf8(k).ok()?, 16).ok()?;
    }
    Some(Value::Color(c, hex.len() == 8))
}

/// A word, a reserved word, a number (with or without a unit) or an asset id.
fn scalar(t: &str) -> Option<Value> {
    match t {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        "none" => return Some(Value::None),
        "inf" | "+inf" | "-inf" | "nan" => {
            return Some(Value::Float {
                text: t.to_string(),
                value: t.parse().ok()?,
            });
        }
        _ => {}
    }
    let first = *t.as_bytes().first()?;
    if first.is_ascii_alphabetic() || first == b'_' {
        return is_path(t).then(|| Value::Word(t.to_string()));
    }
    if first.is_ascii_digit() || first == b'-' || first == b'+' {
        return number(t).or_else(|| is_id(t).then(|| Value::Word(t.to_string())));
    }
    None
}

fn number(t: &str) -> Option<Value> {
    let sign = if t.starts_with(['-', '+']) { 1 } else { 0 };
    let s = &t[sign..];
    for (prefix, radix) in [("0x", 16), ("0b", 2)] {
        if let Some(d) = s.strip_prefix(prefix) {
            if d.is_empty()
                || d.starts_with('_')
                || !d.bytes().all(|c| c == b'_' || (c as char).is_digit(radix))
            {
                return None;
            }
            let v = i64::from_str_radix(&format!("{}{}", &t[..sign], d.replace('_', "")), radix)
                .ok()?;
            return Some(Value::Int(v));
        }
    }
    let b = s.as_bytes();
    let digits = |i: usize| -> Option<usize> {
        if !b.get(i)?.is_ascii_digit() {
            return None;
        }
        Some(
            i + b[i..]
                .iter()
                .take_while(|c| c.is_ascii_digit() || **c == b'_')
                .count(),
        )
    };
    let mut n = digits(0)?;
    let mut float = false;
    if b.get(n) == Some(&b'.') {
        n = digits(n + 1)?;
        float = true;
    }
    if matches!(b.get(n), Some(b'e' | b'E')) {
        let k = n + 1 + matches!(b.get(n + 1), Some(b'+' | b'-')) as usize;
        if let Some(e) = digits(k) {
            n = e;
            float = true;
        }
    }
    let num = &t[..sign + n];
    let clean = if num.contains('_') {
        num.replace('_', "").into()
    } else {
        std::borrow::Cow::Borrowed(num)
    };
    let rest = &s[n..];
    Some(if rest.is_empty() {
        if float {
            Value::Float {
                text: t.to_string(),
                value: clean.parse().ok()?,
            }
        } else {
            Value::Int(clean.parse().ok()?)
        }
    } else if is_unit(rest) {
        Value::Number {
            value: clean.parse().ok()?,
            unit: rest.to_string(),
        }
    } else {
        return None;
    })
}
