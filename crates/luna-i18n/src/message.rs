//! What code passes to resolve a message: its arguments, a message to bind, a text that may be
//! one.

/// An argument of a message.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    /// Formatted for the language: `12,345` in `en`, `12.345` in `de`.
    Int(i64),
    /// Formatted for the language from its shortest round-trip digits.
    Number(f64),
    /// Inserted as given.
    Str(String),
    /// The message with this key, resolved in the same language without arguments.
    Message(String),
}

/// As a message's arguments are written in JSON: `3`, `1.5`, `"text"`, `{"key": "id"}`.
impl std::fmt::Display for Arg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Arg::Int(i) => write!(f, "{i}"),
            Arg::Number(n) => write!(f, "{n}"),
            Arg::Str(s) => write!(f, "{s:?}"),
            Arg::Message(k) => write!(f, "{{\"key\": {k:?}}}"),
        }
    }
}

macro_rules! ints {
    ($($t:ty),*) => {$(
        impl From<$t> for Arg {
            fn from(v: $t) -> Arg {
                Arg::Int(v as i64)
            }
        }
    )*};
}
ints!(i8, i16, i32, i64, u8, u16, u32, isize);

impl From<usize> for Arg {
    fn from(v: usize) -> Arg {
        i64::try_from(v).map_or(Arg::Number(v as f64), Arg::Int)
    }
}

impl From<u64> for Arg {
    fn from(v: u64) -> Arg {
        i64::try_from(v).map_or(Arg::Number(v as f64), Arg::Int)
    }
}

impl From<f32> for Arg {
    fn from(v: f32) -> Arg {
        Arg::Number(v as f64)
    }
}

impl From<f64> for Arg {
    fn from(v: f64) -> Arg {
        Arg::Number(v)
    }
}

impl From<&str> for Arg {
    fn from(v: &str) -> Arg {
        Arg::Str(v.to_string())
    }
}

impl From<String> for Arg {
    fn from(v: String) -> Arg {
        Arg::Str(v)
    }
}

impl From<Message> for Arg {
    fn from(m: Message) -> Arg {
        Arg::Message(m.key)
    }
}

/// A message's arguments by name ([`crate::args!`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args(Vec<(String, Arg)>);

impl Args {
    pub fn get(&self, name: &str) -> Option<&Arg> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, a)| a)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The arguments of a JSON object: a number integral below 2^53 is an integer, another
    /// number a number, a string a string, `{"key": "id"}` a message. Other values and other
    /// JSON are no argument.
    pub fn from_json(v: &serde_json::Value) -> Args {
        let arg = |v: &serde_json::Value| match v {
            serde_json::Value::Number(n) => {
                let f = n.as_f64()?;
                let whole = f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0;
                Some(if whole {
                    Arg::Int(f as i64)
                } else {
                    Arg::Number(f)
                })
            }
            serde_json::Value::String(s) => Some(Arg::Str(s.clone())),
            serde_json::Value::Object(o) => match o.get("key") {
                Some(serde_json::Value::String(k)) if o.len() == 1 => Some(Arg::Message(k.clone())),
                _ => None,
            },
            _ => None,
        };
        let pairs = v.as_object().into_iter().flatten();
        Args(
            pairs
                .filter_map(|(n, v)| Some((n.clone(), arg(v)?)))
                .collect(),
        )
    }

    /// The arguments of JSON object `v` as [`Args::from_json`] reads them, refusing what it
    /// would skip: anything but an object, and an argument that is not a number, a string or
    /// `{"key": id}`, named in the error.
    pub fn try_from_json(v: &serde_json::Value) -> Result<Args, String> {
        let Some(fields) = v.as_object() else {
            return Err(format!("the arguments are an object, not {v}"));
        };
        let args = Args::from_json(v);
        match fields.iter().find(|(n, _)| args.get(n).is_none()) {
            Some((n, x)) => Err(format!(
                "argument `{n}` is {x}; a message's arguments are numbers, strings and {{ key }}"
            )),
            None => Ok(args),
        }
    }

    /// Each argument by name, in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Arg)> {
        self.0.iter().map(|(n, a)| (n.as_str(), a))
    }

    /// The arguments as the JSON object [`Args::from_json`] reads.
    pub fn to_json(&self) -> serde_json::Value {
        let value = |a: &Arg| match a {
            Arg::Int(i) => serde_json::json!(i),
            Arg::Number(n) => serde_json::json!(n),
            Arg::Str(s) => serde_json::json!(s),
            Arg::Message(k) => serde_json::json!({ "key": k }),
        };
        let pairs = self.0.iter().map(|(n, a)| (n.clone(), value(a)));
        serde_json::Value::Object(pairs.collect())
    }
}

impl From<Vec<(String, Arg)>> for Args {
    fn from(pairs: Vec<(String, Arg)>) -> Args {
        Args(pairs)
    }
}

/// A message to bind or pass: its key and arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub key: String,
    pub args: Args,
}

/// The message with key `key`, without arguments.
pub fn msg(key: impl Into<String>) -> Message {
    Message {
        key: key.into(),
        args: Args::default(),
    }
}

impl Message {
    pub fn with(mut self, args: Args) -> Message {
        self.args = args;
        self
    }
}

/// Text to show: as written, or a message resolved in the active language.
#[derive(Clone, Debug, PartialEq)]
pub enum Text {
    Plain(String),
    Message(Message),
}

/// Text as written, from any borrowed string: `&str`, `&String`, or the `&&str` of a list.
impl<T: AsRef<str> + ?Sized> From<&T> for Text {
    fn from(s: &T) -> Text {
        Text::Plain(s.as_ref().to_string())
    }
}

impl From<String> for Text {
    fn from(s: String) -> Text {
        Text::Plain(s)
    }
}

impl From<Message> for Text {
    fn from(m: Message) -> Text {
        Text::Message(m)
    }
}

/// A piece of a message's text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Part {
    Lit(String),
    Arg(String),
}

/// A message's text, parsed once when its table loads.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Template {
    pub parts: Vec<Part>,
    /// As written.
    pub raw: String,
}

/// What a message's text is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Token<'a> {
    Char(char),
    /// `{{` or `}}`, a literal brace.
    Brace(&'a str),
    /// `{name}`: the text written and the name.
    Placeholder(&'a str, &'a str),
    /// A BBCode tag, `[b]`, `[/b]` or `[color=#7fd4ff]`, kept as written.
    Tag(&'a str),
}

fn is_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The tag starting `text`, if it starts with one: `[`, maybe `/`, a letter, and on to `]`.
fn tag(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('[')?;
    let name = inner.strip_prefix('/').unwrap_or(inner);
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let end = text
        .find([']', '\n'])
        .filter(|&e| text[e..].starts_with(']'))?;
    Some(&text[..=end])
}

/// The tokens of `text`; an error is a character offset and what is wrong there.
pub(crate) fn scan(text: &str) -> Result<Vec<Token<'_>>, (usize, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    let offset = |rest: &str| text[..text.len() - rest.len()].chars().count();
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("{{") || rest.starts_with("}}") {
            out.push(Token::Brace(&rest[..2]));
            rest = &rest[2..];
        } else if c == '{' {
            let Some(end) = rest.find('}') else {
                return Err((
                    offset(rest),
                    "a { that nothing closes; write {{ for a brace".into(),
                ));
            };
            let (written, name) = (&rest[..=end], &rest[1..end]);
            if !is_name(name) {
                let why = match name.contains(',') {
                    true => {
                        format!("{written} is not a placeholder; write the forms as one, other")
                    }
                    false => {
                        format!("{written} is not a placeholder: a name is letters, digits and _")
                    }
                };
                return Err((offset(rest), why));
            }
            out.push(Token::Placeholder(written, name));
            rest = &rest[end + 1..];
        } else if c == '}' {
            return Err((
                offset(rest),
                "a } that opens nothing; write }} for a brace".into(),
            ));
        } else if let Some(t) = tag(rest) {
            if let Some(open) = t.find('{').filter(|&i| !t[i..].starts_with("{{")) {
                let placeholder = t[open..].split_inclusive('}').next().unwrap_or("");
                let why = format!(
                    "{placeholder} is inside the tag {t}; an argument is text, never markup"
                );
                return Err((offset(rest) + t[..open].chars().count(), why));
            }
            out.push(Token::Tag(t));
            rest = &rest[t.len()..];
        } else {
            out.push(Token::Char(c));
            rest = &rest[c.len_utf8()..];
        }
    }
    Ok(out)
}

impl Template {
    pub(crate) fn parse(text: &str) -> Result<Template, (usize, String)> {
        let mut parts = Vec::new();
        let mut lit = String::new();
        for t in scan(text)? {
            match t {
                Token::Char(c) => lit.push(c),
                Token::Brace(b) => lit.push_str(&b[..1]),
                Token::Tag(t) => lit.push_str(t),
                Token::Placeholder(_, name) => {
                    if !lit.is_empty() {
                        parts.push(Part::Lit(std::mem::take(&mut lit)));
                    }
                    parts.push(Part::Arg(name.to_string()));
                }
            }
        }
        if !lit.is_empty() {
            parts.push(Part::Lit(lit));
        }
        Ok(Template {
            parts,
            raw: text.to_string(),
        })
    }
}
