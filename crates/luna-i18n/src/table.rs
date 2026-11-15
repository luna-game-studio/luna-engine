//! A string table read: its language, from its file name, and its messages, each id the path of
//! nested tables down to a table holding `text` or plural forms.

use luna_data::{Item, Pos, Table, Value};

use crate::message::Template;

/// The plural categories CLDR names, in the order `icu_plurals` numbers them.
pub(crate) const FORMS: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// A message's keys, which are never id parts.
const RESERVED: [&str; 9] = [
    "text",
    "zero",
    "one",
    "two",
    "few",
    "many",
    "other",
    "description",
    "source",
];

impl Msg {
    /// Its text fields as written: `text`, or the plural forms by name.
    pub(crate) fn view(&self) -> serde_json::Map<String, serde_json::Value> {
        let text = std::iter::once(("text", &self.text));
        let forms = FORMS.iter().copied().zip(&self.plural);
        let fields = text
            .chain(forms)
            .filter_map(|(k, t)| Some((k.to_string(), t.as_ref()?.raw.clone().into())));
        fields.collect()
    }
}

/// One message of a table.
#[derive(Clone, Debug)]
pub(crate) struct Msg {
    pub id: String,
    /// The message's table.
    pub at: Pos,
    /// `text`, for a message without plural forms.
    pub text: Option<Template>,
    /// The plural forms, by [`FORMS`] index.
    pub plural: [Option<Template>; 6],
    /// `source`: the hash of the English it was translated from.
    pub source: Option<u64>,
    /// `source` as written, when it is.
    pub source_text: Option<String>,
    /// Its `description`, when it has one.
    pub description: Option<String>,
    /// The hash of its own text fields: in English, what a translation's `source` must be.
    pub view: u64,
}

/// A table file read.
#[derive(Clone, Debug)]
pub(crate) struct File {
    pub path: String,
    pub language: String,
    pub messages: Vec<Msg>,
    /// `[assets]`: the assets the language shows in place of others.
    pub assets: Vec<crate::remap::Remap>,
}

/// The language of a table file named `<lang>.strings.toml` or `<lang>.strings.json`; `None`
/// for any other file.
pub(crate) fn language_of(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next()?;
    name.strip_suffix(".strings.toml")
        .or_else(|| name.strip_suffix(".strings.json"))
}

/// The model of a table's text: JSON, or TOML natively.
fn parse(path: &str, text: &str, json: bool) -> Result<Item, Vec<String>> {
    let errors = |e: Vec<luna_data::Diagnostic>| e.iter().map(|d| format!("{path}:{d}")).collect();
    if json {
        return luna_data::json::parse(text).map_err(errors);
    }
    #[cfg(not(target_arch = "wasm32"))]
    return luna_data::toml::parse(text).map_err(errors);
    #[cfg(target_arch = "wasm32")]
    Err(vec![format!(
        "{path}: TOML tables are read natively only; packs carry JSON"
    )])
}

/// Who a table belongs to: a module, whose ids start with its prefix, or the project.
#[derive(Clone, Copy)]
pub(crate) struct Owner<'a> {
    pub name: &'a str,
    /// `game.hud.` for module `game.hud`, `ui.` for `luna.ui`; empty for the project.
    pub prefix: &'a str,
}

/// The prefix of module `name`'s ids: its name without a leading `luna.`, then a dot.
pub(crate) fn prefix(name: &str) -> String {
    format!("{}.", name.strip_prefix("luna.").unwrap_or(name))
}

/// `path:line:col: message`, or `path: message` for a value JSON gave.
pub(crate) fn located(path: &str, pos: Pos, message: impl std::fmt::Display) -> String {
    match pos == Pos::NONE {
        true => format!("{path}: {message}"),
        false => format!("{path}:{}:{}: {message}", pos.line, pos.col),
    }
}

/// Reads table `path` of `owner`, JSON or TOML; `None` when it is no table file. A message that
/// breaks a rule is left out, with a problem naming its `path:line:col`.
pub(crate) fn read(
    path: &str,
    bytes: &[u8],
    json: bool,
    owner: Owner,
) -> (Option<File>, Vec<String>) {
    let Some(language) = language_of(path) else {
        return (None, Vec::new());
    };
    match luna_app::lang::spelling(language) {
        Ok(tag) if tag == language => {}
        Ok(tag) => return (None, vec![format!("{path}: write the language as {tag}")]),
        Err(e) => return (None, vec![format!("{path}: {e}")]),
    }
    let mut problems = Vec::new();
    let text = String::from_utf8_lossy(bytes);
    let item = match parse(path, &text, json) {
        Ok(item) => item,
        Err(e) => return (None, e),
    };
    let mut file = File {
        path: path.to_string(),
        language: language.to_string(),
        messages: Vec::new(),
        assets: Vec::new(),
    };
    if let Some(root) = item.as_table() {
        file.assets = crate::remap::read(path, root, &mut problems);
        let mut ids = root.clone();
        ids.remove("assets");
        walk(&mut file, owner, "", &ids, &mut problems);
    }
    (Some(file), problems)
}

fn walk(file: &mut File, owner: Owner, id: &str, table: &Table, problems: &mut Vec<String>) {
    for (key, item) in table.iter() {
        let Some(t) = item.as_table() else { continue };
        if RESERVED.contains(&key.name.as_str()) {
            let why = format!(
                "{} is never an id part: text, zero, one, two, few, many, other, description \
                 and source are a message's keys",
                key.name
            );
            problems.push(located(&file.path, item.at, why));
            continue;
        }
        if key.name.contains('.') {
            let why = format!(
                "[\"{0}\"] is one key with dots in it; write [{0}]",
                key.name
            );
            problems.push(located(&file.path, item.at, why));
            continue;
        }
        let id = match id.is_empty() {
            true => key.name.clone(),
            false => format!("{id}.{}", key.name),
        };
        let string = |k: &str| t.get(k).is_some_and(|i| i.as_str().is_some());
        if string("text") || FORMS.iter().any(|f| string(f)) {
            if !id.starts_with(owner.prefix) {
                let why = format!(
                    "{}'s ids start with {}; this one is {id}",
                    owner.name, owner.prefix
                );
                problems.push(located(&file.path, item.at, why));
            } else {
                message(file, &id, item.at, t, problems);
            }
        }
        walk(file, owner, &id, t, problems);
    }
}

/// Where character `offset` of a string written at `at` is.
// shortcut: counts from the opening quote, so a basic string with escapes before the offset, or
// a multi-line string, is off; walk the string's text when a check needs those exact.
fn inside(at: Pos, offset: usize) -> Pos {
    match at == Pos::NONE {
        true => at,
        false => Pos {
            line: at.line,
            col: at.col + 1 + offset as u32,
        },
    }
}

fn message(file: &mut File, id: &str, at: Pos, t: &Table, problems: &mut Vec<String>) {
    let mut view = Table::new();
    let before = problems.len();
    let mut form = |name: &str| -> Option<Template> {
        let item = t.get(name)?;
        let s = item.as_str()?;
        view.insert(name, Item::new(Value::String(s.to_string())));
        match Template::parse(s) {
            Ok(t) => Some(t),
            Err((offset, why)) => {
                problems.push(located(&file.path, inside(item.at, offset), why));
                None
            }
        }
    };
    let text = form("text");
    let plural = FORMS.map(&mut form);
    if problems.len() > before {
        return;
    }
    let source_text = t.get("source").and_then(Item::as_str).map(str::to_string);
    let hex =
        |s: &String| s.len() == 16 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let source = source_text
        .as_ref()
        .filter(|s| hex(s))
        .and_then(|s| u64::from_str_radix(s, 16).ok());
    file.messages.push(Msg {
        id: id.to_string(),
        at,
        text,
        plural,
        source,
        source_text,
        description: t
            .get("description")
            .map(|d| d.as_str().unwrap_or_default().to_string()),
        view: Item::new(Value::Table(view)).hash64(),
    });
}
