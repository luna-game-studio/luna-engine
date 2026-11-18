//! The luna text format: every file of a luna game before packaging. A file is a list of
//! sections, each a `[kind name key=value]` header and the lines below it (`key = value`, a bare
//! `key`, or `-key`), with the comments that precede them. Values are typed by their form
//! (numbers with units, colours, words, references, …); what they mean comes from the field they
//! are written to, which this crate does not know. Schema types map to documents through serde.

mod de;
mod parse;
mod ser;
mod value;
mod write;

use std::fmt;

pub use de::from_document;
pub use luna_data::AssetId;
pub use parse::parse;
pub use ser::{attr, attr_word, to_document, word};
pub use value::Value;
pub use write::write;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub sections: Vec<Section>,
}

/// Where a section or line starts: 1-based line and column (in characters).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    /// Comment lines before the header, without the `//`.
    pub comments: Vec<String>,
    pub kind: String,
    /// A word or a name path; for `[when]`, the tags joined by single spaces.
    pub name: Option<String>,
    pub attrs: Vec<(String, Value)>,
    /// The comment after the header on its line.
    pub comment: Option<String>,
    pub lines: Vec<Line>,
    /// Comment lines after the file's last line; only the last section has them.
    pub end_comments: Vec<String>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Comment lines before the line, without the `//`.
    pub comments: Vec<String>,
    pub key: String,
    pub op: Op,
    /// The comment after the value on its line.
    pub comment: Option<String>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// `key = value`
    Set(Value),
    /// A bare `key`: adds what the key names with its defaults.
    Add,
    /// `-key`: removes what the key names.
    Remove,
}

impl Line {
    pub fn set(key: impl Into<String>, value: Value) -> Line {
        Line {
            comments: Vec::new(),
            key: key.into(),
            op: Op::Set(value),
            comment: None,
            span: Span::default(),
        }
    }
}

impl Document {
    /// Applies each `[when tags]` section to the section before it when all its tags are in
    /// `tags`, and drops it otherwise. A line of a `[when]` replaces the line with its key, so
    /// later sections win.
    pub fn resolve<T: AsRef<str>>(&self, tags: &[T]) -> Document {
        let mut sections: Vec<Section> = Vec::new();
        for s in &self.sections {
            if s.kind != "when" {
                sections.push(s.clone());
                continue;
            }
            let active = s
                .name
                .as_deref()
                .unwrap_or("")
                .split(' ')
                .all(|t| tags.iter().any(|a| a.as_ref() == t));
            let Some(target) = sections.last_mut().filter(|_| active) else {
                continue;
            };
            for line in &s.lines {
                match target.lines.iter_mut().find(|l| l.key == line.key) {
                    Some(l) => *l = line.clone(),
                    None => target.lines.push(line.clone()),
                }
            }
        }
        Document { sections }
    }
}

/// A parse or schema error at a line and column; line 0 when no position is known.
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub line: u32,
    pub col: u32,
    pub message: String,
}

impl Error {
    pub(crate) fn new(span: Span, message: impl Into<String>) -> Error {
        Error {
            line: span.line,
            col: span.col,
            message: message.into(),
        }
    }

    /// Gives an error without a position the one of `span`.
    pub(crate) fn at(mut self, span: Span) -> Error {
        if self.line == 0 {
            self.line = span.line;
            self.col = span.col;
        }
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.line == 0 {
            write!(f, "{}", self.message)
        } else {
            write!(f, "{}:{}: {}", self.line, self.col, self.message)
        }
    }
}

impl std::error::Error for Error {}

impl serde::de::Error for Error {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Error::new(Span::default(), msg.to_string())
    }
}

impl serde::ser::Error for Error {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Error::new(Span::default(), msg.to_string())
    }
}

/// A path a file writes, from the file's directory, with `.` and `..` resolved: none when it is
/// absolute or leaves that directory. What a manifest names (a module's entry, the files a
/// module reads) is read so, and never outside the manifest's directory.
pub fn within(path: &str) -> Option<String> {
    let absolute = path.starts_with(['/', '\\']) || path.contains(':');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    (!absolute && !parts.is_empty()).then(|| parts.join("/"))
}
