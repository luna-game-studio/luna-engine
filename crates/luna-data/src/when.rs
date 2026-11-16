//! Feature overrides: a table's `when` key holds sub-tables keyed by tag sets (`web`,
//! `"web+debug"`), each merged into the table while all its tags are active. Active overrides
//! apply from fewer tags to more, so the one naming more tags wins; two with as many tags that
//! set one key are an error, since key order means nothing.

use crate::{Diagnostic, Item, Key, Pos, Table, Value, Where};

/// The model with every active override merged into its table and every `when` gone.
pub fn resolve<T: AsRef<str>>(item: &Item, tags: &[T]) -> Result<Item, Vec<Diagnostic>> {
    let tags: Vec<&str> = tags.iter().map(AsRef::as_ref).collect();
    let mut errors = Vec::new();
    let out = walk(item, Some(&tags), &mut errors);
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// The ties some build would meet: every two overrides of a table with as many tags that set
/// one key, since a build with both their tags activates both.
pub fn conflicts(item: &Item) -> Vec<Diagnostic> {
    let mut errors = Vec::new();
    walk(item, None, &mut errors);
    errors
}

/// `item` with each table's overrides applied when `tags` are given, or only checked when not.
fn walk(item: &Item, tags: Option<&[&str]>, errors: &mut Vec<Diagnostic>) -> Item {
    let value = match &item.value {
        Value::Array(a) => Value::Array(a.iter().map(|i| walk(i, tags, errors)).collect()),
        Value::Table(t) => {
            let mut out = Table::new();
            let mut when = None;
            for (k, v) in t.iter() {
                match &v.value {
                    Value::Table(w) if k.name == "when" => when = Some(w),
                    _ => out.push(k.clone(), walk(v, tags, errors)),
                }
            }
            if let Some(when) = when {
                apply(&mut out, when, tags, errors);
            }
            Value::Table(out)
        }
        v => v.clone(),
    };
    Item { value, at: item.at }
}

struct Override<'a> {
    key: &'a Key,
    tags: Vec<&'a str>,
    table: &'a Table,
}

fn apply(table: &mut Table, when: &Table, tags: Option<&[&str]>, errors: &mut Vec<Diagnostic>) {
    let mut overrides = Vec::new();
    for (key, v) in when.iter() {
        let Value::Table(t) = &v.value else {
            errors.push(Diagnostic::new(
                key.at,
                format!("when.{} is a table of the keys it sets", quoted(&key.name)),
            ));
            continue;
        };
        let set: Vec<&str> = key.name.split('+').map(str::trim).collect();
        if tags.is_none_or(|tags| set.iter().all(|t| tags.contains(t))) {
            overrides.push(Override {
                key,
                tags: set,
                table: t,
            });
        }
    }
    for (i, a) in overrides.iter().enumerate() {
        for b in overrides[i + 1..]
            .iter()
            .filter(|b| b.tags.len() == a.tags.len())
        {
            for path in overlap(a.table, b.table) {
                errors.push(tie(&path, a, b));
            }
        }
    }
    if tags.is_some() {
        overrides.sort_by_key(|o| o.tags.len());
        for o in overrides {
            merge(table, o.table);
        }
    }
}

/// The key paths both tables set: tables merge, so only their leaves can meet.
fn overlap(a: &Table, b: &Table) -> Vec<String> {
    let mut out = Vec::new();
    for (k, va) in a.iter() {
        let Some(vb) = b.get(&k.name) else { continue };
        match (&va.value, &vb.value) {
            (Value::Table(ta), Value::Table(tb)) => out.extend(
                overlap(ta, tb)
                    .into_iter()
                    .map(|p| format!("{}.{p}", k.name)),
            ),
            _ => out.push(k.name.clone()),
        }
    }
    out
}

/// Writes `over` into `table`, table by table, its values in place of `table`'s.
pub fn merge(table: &mut Table, over: &Table) {
    for (k, v) in over.iter() {
        match (table.get_mut(&k.name), &v.value) {
            (
                Some(Item {
                    value: Value::Table(t),
                    ..
                }),
                Value::Table(o),
            ) => merge(t, o),
            _ => table.insert(k.name.clone(), v.clone()),
        }
    }
}

fn tie(path: &str, a: &Override, b: &Override) -> Diagnostic {
    let line = |o: &Override| match o.key.at {
        Pos::NONE => String::new(),
        p => format!(" (line {})", p.line),
    };
    let mut all = a.tags.clone();
    all.extend(b.tags.iter().filter(|t| !a.tags.contains(t)));
    let active = match all.split_last() {
        Some((last, [first])) => format!("{first} and {last} both"),
        Some((last, rest)) => format!("{} and {last} all", rest.join(", ")),
        None => String::new(),
    };
    Diagnostic {
        at: Where::Pos(b.key.at),
        message: format!(
            "{path} is set by when.{}{} and when.{}{} with {active} active; give one of them \
             both tags (when.\"{}\")",
            quoted(&a.key.name),
            line(a),
            quoted(&b.key.name),
            line(b),
            all.join("+"),
        ),
    }
}

/// A tag set as a key: bare when it can be, quoted otherwise.
fn quoted(set: &str) -> String {
    if set
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        set.to_string()
    } else {
        format!("\"{set}\"")
    }
}
