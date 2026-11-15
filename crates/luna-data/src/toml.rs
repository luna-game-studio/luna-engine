//! TOML to the model, with a position on every key and value, and the model to new text.

use ::toml::Spanned;
use ::toml::de::{DeTable, DeValue};
use std::cell::Cell;

use crate::model::no_null;
pub use crate::write::{Width, write};
use crate::{Diagnostic, Float, Item, Key, Pos, Table, Value, Where};

/// Reads TOML 1.1 into the model, reporting every error the parser recovers from.
pub fn parse(text: &str) -> Result<Item, Vec<Diagnostic>> {
    let (root, errors) = DeTable::parse_recoverable(text);
    let mut r = Reader {
        lines: Lines::new(text),
        errors: Vec::new(),
    };
    let item = r.table(root.into_inner(), Pos { line: 1, col: 1 });
    let top = item.as_table().expect("a document is a table");
    if let Some(Value::Table(_)) = top.get("entity").map(|e| &e.value) {
        let at = top.iter().find(|(k, _)| k.name == "entity").unwrap().0.at;
        r.errors.push(Diagnostic::new(
            at,
            "entities are an array of tables: write [[entity]]",
        ));
    }
    if top.get("singleton").is_some() || top.get("importer").is_some() {
        r.split_names();
    }
    // An unquoted `@path#id` turns the rest of its line into a comment, which can leave an
    // inline table open over the next lines: the parser's own errors after it are its echoes.
    let mut commented = None;
    let syntax: Vec<_> = errors.iter().map(|e| r.syntax(e, &mut commented)).collect();
    for (d, raw) in syntax {
        let echo = matches!((&d.at, commented), (Where::Pos(p), Some(c)) if raw && *p > c);
        if !echo {
            r.errors.push(d);
        }
    }
    if r.errors.is_empty() {
        return Ok(item);
    }
    r.errors.sort_by_key(|d| match d.at {
        Where::Pos(p) => p,
        Where::Pointer(_) => Pos::NONE,
    });
    Err(r.errors)
}

struct Reader<'t> {
    lines: Lines<'t>,
    errors: Vec<Diagnostic>,
}

impl Reader<'_> {
    /// A parser error reworded when it is one of TOML's traps, and whether it kept the parser's
    /// own words.
    fn syntax(&self, e: &::toml::de::Error, commented: &mut Option<Pos>) -> (Diagnostic, bool) {
        let text = self.lines.text;
        let span = e.span().unwrap_or(text.len()..text.len());
        let at = self.lines.pos(span.start);
        let token = &text[span.clone()];
        let line_start = text[..span.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = text[span.start..]
            .find('\n')
            .map_or(text.len(), |i| span.start + i);
        let line = &text[line_start..line_end];
        let after = text.get(span.end..line_end).unwrap_or("");
        let message = e.message();
        let word = |t: &str| {
            t.starts_with(|c: char| c.is_ascii_alphabetic())
                && t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        };
        let reworded = if message.starts_with("cannot extend value of type inline table") {
            let field = after
                .split('=')
                .next()
                .unwrap_or("")
                .trim()
                .trim_start_matches('.');
            let inline = format!("{token} =");
            let lines: Vec<_> = text[..line_start].lines().collect();
            let first = lines
                .iter()
                .enumerate()
                .rev()
                .take_while(|(_, l)| !l.trim_start().starts_with('['))
                .find(|(_, l)| l.replace(' ', "").starts_with(&inline.replace(' ', "")))
                .map(|(i, l)| format!(" at {}:{}", i + 1, l.len() - l.trim_start().len() + 1));
            format!(
                "{token} is an inline table{}; add {field} inside its braces, or write every field as {token}.<field> lines",
                first.unwrap_or_default()
            )
        } else if message == "duplicate key" {
            match first_of(text, token, span.start) {
                Some(i) => format!(
                    "`{token}` is written twice: at {} and {}",
                    show(self.lines.pos(i)),
                    show(at)
                ),
                None => format!("`{token}` is written twice"),
            }
        } else if message.starts_with("invalid unquoted key") && token == "::" {
            let at = self
                .lines
                .pos(line_start + line.len() - line.trim_start().len());
            let message = match line.trim_start().strip_prefix('[') {
                Some(header) => {
                    // `[[…]]` is an array's header: its brackets stay doubled.
                    let (open, close) = match header.strip_prefix('[') {
                        Some(_) => ("[[", "]]"),
                        None => ("[", "]"),
                    };
                    let name = header
                        .trim_start_matches('[')
                        .split(']')
                        .next()
                        .unwrap_or("");
                    format!(
                        "a name holding :: is quoted: {open}\"{}\"{close}",
                        name.trim()
                    )
                }
                None => {
                    let (key, value) = line.split_once('=').unwrap_or((line, ""));
                    format!(
                        "a full component name is quoted: \"{}\" = {}",
                        key.trim(),
                        value.trim()
                    )
                }
            };
            return (Diagnostic::new(at, message), false);
        } else if token == "none" || token == "null" {
            no_null(token)
        } else if token.starts_with(['@', '&']) {
            let end = text[span.start..line_end]
                .find(|c: char| c.is_whitespace() || ",]}".contains(c))
                .map_or(line_end, |i| span.start + i);
            let reference = &text[span.start..end];
            if reference.contains('#') {
                *commented = Some((*commented).map_or(at, |c: Pos| c.min(at)));
            }
            format!("a reference is a string: write \"{reference}\"")
        } else if word(token)
            && ["invalid boolean", "invalid float", "string values"]
                .iter()
                .any(|m| message.starts_with(m))
        {
            format!("a name is a string: write \"{token}\"")
        } else if let Some(unit) = token
            .find(|c: char| c.is_ascii_alphabetic())
            .filter(|&i| i > 0 && token[..i].parse::<f64>().is_ok())
        {
            format!(
                "a number carries no unit: write {}, in the field's unit",
                &token[..unit]
            )
        } else {
            return (Diagnostic::new(at, message), true);
        };
        (Diagnostic::new(at, reworded), false)
    }

    /// Headers that split a dotted module or importer name into nested tables:
    /// `[singleton.luna.script]` for `[singleton."luna.script"]`.
    fn split_names(&mut self) {
        let text = self.lines.text;
        for (i, line) in text.lines().enumerate() {
            let Some(header) = line
                .trim_start()
                .strip_prefix('[')
                .filter(|h| !h.starts_with('['))
            else {
                continue;
            };
            let header = header.split(']').next().unwrap_or("");
            let keys: Vec<&str> = header.split('.').map(str::trim).collect();
            let what = match keys[0] {
                "singleton" => "module",
                "importer" => "importer",
                _ => continue,
            };
            if keys.len() < 3 || keys[1].starts_with(['"', '\'']) || keys[2] == "when" {
                continue;
            }
            let end = keys.iter().position(|k| *k == "when").unwrap_or(keys.len());
            let rest: String = keys[end..].iter().map(|k| format!(".{k}")).collect();
            let dot = line.find('.').map_or(0, |i| i + 1);
            let col = dot + line[dot..].len() - line[dot..].trim_start().len();
            self.errors.push(Diagnostic::new(
                Pos {
                    line: i as u32 + 1,
                    col: line[..col].chars().count() as u32 + 1,
                },
                format!(
                    "{what} names hold dots; quote them: [{}.\"{}\"{rest}]",
                    keys[0],
                    keys[1..end].join(".")
                ),
            ));
        }
    }

    fn table(&mut self, table: DeTable, at: Pos) -> Item {
        let mut entries: Vec<_> = table.into_iter().collect();
        // The parser's map sorts keys by name; the model keeps them in reading order.
        entries.sort_by_key(|(k, _)| k.span().start);
        let mut out = Table::with_capacity(entries.len());
        for (k, v) in entries {
            let key = Key {
                at: self.lines.pos(k.span().start),
                name: k.into_inner().into_owned(),
            };
            let item = self.item(v);
            out.push(key, item);
        }
        Item {
            value: Value::Table(out),
            at,
        }
    }

    fn item(&mut self, v: Spanned<DeValue>) -> Item {
        let at = self.lines.pos(v.span().start);
        let value = match v.into_inner() {
            DeValue::String(s) => Value::String(s.into_owned()),
            DeValue::Integer(i) => {
                if i.as_str() == "-0" {
                    self.errors.push(Diagnostic::new(
                        at,
                        "-0 is the integer 0; write -0.0 for negative zero",
                    ));
                }
                let value = i64::from_str_radix(i.as_str(), i.radix());
                if value.is_err() {
                    let message = match i.as_str().starts_with('-') {
                        true => format!("an integer is at least {}", i64::MIN),
                        false => format!("an integer is at most {}", i64::MAX),
                    };
                    self.errors.push(Diagnostic::new(at, message));
                }
                Value::Int(value.unwrap_or(0))
            }
            DeValue::Float(f) => Value::Float(Float {
                value: f.as_str().parse().unwrap_or(f64::NAN),
                text: Some(f.as_str().into()),
            }),
            DeValue::Boolean(b) => Value::Bool(b),
            DeValue::Datetime(_) => {
                self.errors.push(Diagnostic::new(
                    at,
                    "luna takes no dates; write the value as a string or a number in the field's unit",
                ));
                Value::Bool(false)
            }
            DeValue::Array(a) => Value::Array(a.into_iter().map(|v| self.item(v)).collect()),
            DeValue::Table(t) => return self.table(t, at),
        };
        Item { value, at }
    }
}

/// Where `key`, written again at `before`, was first written: the nearest earlier occurrence as a key.
fn first_of(text: &str, key: &str, before: usize) -> Option<usize> {
    if key.is_empty() {
        return None;
    }
    let mut end = before;
    while let Some(i) = text[..end].rfind(key) {
        let pre = text[..i].chars().next_back();
        let post = text[i + key.len()..].chars().next();
        if pre.is_none_or(|c| c.is_whitespace() || "{,[.".contains(c))
            && post.is_none_or(|c| c.is_whitespace() || "=.]".contains(c))
        {
            return Some(i);
        }
        end = i;
    }
    None
}

fn show(p: Pos) -> String {
    format!("{}:{}", p.line, p.col)
}

/// Byte offsets to lines and columns, the columns in characters.
pub(crate) struct Lines<'t> {
    text: &'t str,
    starts: Vec<usize>,
    /// The last position asked for, as its line's index, its offset and its column from 0: a
    /// reader asks in reading order, so the next one counts on from there.
    last: Cell<(usize, usize, usize)>,
}

impl<'t> Lines<'t> {
    pub(crate) fn new(text: &'t str) -> Lines<'t> {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Lines {
            text,
            starts,
            last: Cell::new((0, 0, 0)),
        }
    }

    pub(crate) fn pos(&self, offset: usize) -> Pos {
        let offset = offset.min(self.text.len());
        let (mut line, mut from, mut col) = self.last.get();
        let next = self.starts.get(line + 1).copied().unwrap_or(usize::MAX);
        if offset < from || offset >= next {
            line = self.starts.partition_point(|&s| s <= offset) - 1;
            from = self.starts[line];
            col = 0;
        }
        col += self.text[from..offset].chars().count();
        self.last.set((line, offset, col));
        Pos {
            line: line as u32 + 1,
            col: col as u32 + 1,
        }
    }
}
