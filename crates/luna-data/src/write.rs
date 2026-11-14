//! New TOML text in the canonical layout, in TOML 1.0 so tools that know only 1.0 read it.
//! The writer keeps the model's key order; whoever builds the model puts it in canonical order.

use std::fmt::{Display, LowerExp};

use crate::{Float, Item, Pos, Table, Value};

/// The width of the float fields being written: their values are written in the shortest text
/// that reads back to the same number at this width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    F32,
    F64,
}

/// The longest line a component, blob or array is written on before it is split.
const LINE: usize = 100;

/// New text for a model already in its canonical order: top-level tables become headers,
/// arrays of tables `[[…]]` entries; a top-level table holding only named tables (`singleton`,
/// `importer`, a project's `module`) gets a header per name, and `when` overrides a header each
/// after their table.
pub fn write(table: &Table, width: Width) -> String {
    let mut out = String::new();
    // TOML takes the root's own keys before its first header.
    for (k, v) in table.iter().filter(|(_, v)| !header_like(v)) {
        body(&mut out, &key(&k.name), v, width);
    }
    for (k, v) in table.iter() {
        match &v.value {
            Value::Table(t) => header(&mut out, &[&k.name], t, false, width),
            Value::Array(a) if header_like(v) => {
                for e in a {
                    header(&mut out, &[&k.name], e.as_table().unwrap(), true, width);
                }
            }
            _ => {}
        }
    }
    out
}

/// A table, or a non-empty array of tables.
fn header_like(item: &Item) -> bool {
    match &item.value {
        Value::Table(_) => true,
        Value::Array(a) => !a.is_empty() && a.iter().all(|e| e.as_table().is_some()),
        _ => false,
    }
}

pub(crate) fn header(out: &mut String, path: &[&str], table: &Table, entry: bool, width: Width) {
    let named = path.len() == 1 && !entry && is_named(table);
    if !named {
        if !out.is_empty() {
            out.push('\n');
        }
        let name = path.iter().map(|k| key(k)).collect::<Vec<_>>().join(".");
        let (open, close) = if entry { ("[[", "]]") } else { ("[", "]") };
        out.push_str(&format!("{open}{name}{close}\n"));
    }
    let when = table
        .get("when")
        .and_then(Item::as_table)
        .filter(|w| w.iter().all(|(_, v)| v.as_table().is_some()));
    for (k, v) in table.iter() {
        if !named && !(when.is_some() && k.name == "when") {
            body(out, &key(&k.name), v, width);
        }
    }
    if named {
        for (k, v) in table.iter() {
            header(
                out,
                &[path[0], &k.name],
                v.as_table().unwrap(),
                false,
                width,
            );
        }
    }
    for (tags, t) in when.iter().flat_map(|w| w.iter()) {
        let mut sub = path.to_vec();
        sub.extend(["when", &tags.name]);
        header(out, &sub, t.as_table().unwrap(), false, width);
    }
}

/// A table of named tables: none of its keys is a component, which starts upper case.
fn is_named(table: &Table) -> bool {
    !table.is_empty()
        && table.iter().all(|(k, v)| {
            v.as_table().is_some()
                && k.name != "when"
                && !k
                    .name
                    .rsplit("::")
                    .next()
                    .unwrap_or("")
                    .starts_with(char::is_uppercase)
        })
}

/// The lines of `key` in a table's body: one line while it fits, else a table's fields as
/// dotted lines and an array's elements one per line.
pub(crate) fn body(out: &mut String, key: &str, item: &Item, width: Width) {
    let line = format!("{key} = {}", inline(item, width));
    if line.chars().count() <= LINE && !line.contains('\n') {
        out.push_str(&line);
        out.push('\n');
        return;
    }
    match &item.value {
        Value::Table(t) if !t.is_empty() => {
            for (k, v) in t.iter() {
                body(out, &format!("{key}.{}", self::key(&k.name)), v, width);
            }
        }
        Value::Array(a) if !a.is_empty() => {
            out.push_str(&format!("{key} = [\n"));
            for e in a {
                out.push_str(&format!("    {},\n", inline(e, width)));
            }
            out.push_str("]\n");
        }
        _ => {
            out.push_str(&line);
            out.push('\n');
        }
    }
}

/// A value on one line (but for a multi-line string).
pub(crate) fn inline(item: &Item, width: Width) -> String {
    match &item.value {
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        // A float made by code with its text keeps it: the scene writer gives an f64 field's
        // value its shortest text, which a file-wide F32 width would cut.
        Value::Float(Float { text: Some(t), .. }) if item.at == Pos::NONE => t.to_string(),
        Value::Float(f) => match width {
            Width::F32 => float(f.value as f32, (f.value as f32).fract() == 0.0),
            Width::F64 => float(f.value, f.value.fract() == 0.0),
        },
        Value::String(s) => string(s),
        Value::Array(a) => {
            let items: Vec<_> = a.iter().map(|e| inline(e, width)).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Table(t) if t.is_empty() => "{}".into(),
        Value::Table(t) => {
            let fields: Vec<_> = t
                .iter()
                .map(|(k, v)| format!("{} = {}", key(&k.name), inline(v, width)))
                .collect();
            format!("{{ {} }}", fields.join(", "))
        }
    }
}

/// The shortest text that reads back to `x`: an integer-valued float as an integer while one
/// reads back exactly, else the shorter of the plain and the exponent form.
fn float<T: Display + LowerExp + PartialOrd + Copy + Into<f64>>(x: T, integral: bool) -> String {
    let v: f64 = x.into();
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "inf" } else { "-inf" }.into();
    }
    if v == 0.0 && v.is_sign_negative() {
        return "-0.0".into();
    }
    if integral && v.abs() < 1e15 {
        return format!("{x}");
    }
    let (plain, exp) = (format!("{x}"), format!("{x:e}"));
    if integral || exp.len() < plain.len() {
        exp
    } else {
        plain
    }
}

/// A basic string, or a multi-line one for text holding newlines: literal unless it holds
/// `'''` or a character a literal string cannot.
fn string(s: &str) -> String {
    if !s.contains('\n') {
        return format!("\"{}\"", escape(s, false));
    }
    let literal =
        !s.contains("'''") && s.chars().all(|c| c == '\t' || c == '\n' || !c.is_control());
    if literal {
        format!("'''\n{s}'''")
    } else {
        format!("\"\"\"\n{}\"\"\"", escape(s, true))
    }
}

fn escape(s: &str, multi_line: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' if multi_line => out.push('\n'),
            '\n' => out.push_str("\\n"),
            '\t' => out.push('\t'),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// A key, bare when it can be and quoted otherwise.
pub(crate) fn key(k: &str) -> String {
    if !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        k.to_string()
    } else {
        format!("\"{}\"", escape(k, false))
    }
}
