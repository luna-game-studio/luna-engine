//! The `.luna` text import descriptions, presets, projects and packages are still written in:
//! its component lines and part sections as the data model, so the entity reader reads them,
//! and its asset values as references.

use luna_data::{Float, Item, Pos, Table, Value};
use luna_ecs::{FieldDesc, FieldHint, Registry, ScalarKind};
use luna_format::{Line, Op, Section, Span};

use crate::asset_ref::AssetRef;
use crate::scene::AssetId;
use crate::text::channel;

/// The name prefix of the section that replaces a part of an import with another file:
/// `[entity root/<part> use=@path#id]`.
pub(crate) const PART_SECTION_ROOT: &str = "root/";

/// The section that replaces part `part` of an import with the asset `to`, as the format writes
/// it: `[entity root/<part> use=@path#id]`.
pub(crate) fn part_use_section(part: &str, to: luna_format::Value) -> String {
    let doc = luna_format::Document {
        sections: vec![Section {
            kind: "entity".into(),
            name: Some(format!("{PART_SECTION_ROOT}{part}")),
            attrs: vec![("use".into(), to)],
            ..Default::default()
        }],
    };
    luna_format::write(&doc)
}

/// Whether `s` is a word of the `.luna` format, as a section name must be.
pub(crate) fn is_word(s: &str) -> bool {
    matches!(luna_format::Value::parse_one(s), Ok(luna_format::Value::Word(w)) if w == s && !w.contains('/'))
}

/// The asset `v` references, for attribute `key`; component and field are left empty.
pub(crate) fn asset_ref(v: &luna_format::Value, key: &str) -> Result<AssetRef, String> {
    match v {
        luna_format::Value::Asset {
            path,
            id: Some(id),
            part,
        } => Ok(AssetRef {
            component: String::new(),
            field: String::new(),
            element: 0,
            id: luna_data::AssetId::parse(id).map_err(|e| e.message)?.bits(),
            path: path.clone(),
            part: part.clone().unwrap_or_default(),
        }),
        _ => Err(format!(
            "`{key}=` takes an asset with its id (`@path#id`), not `{}`",
            v.to_text()
        )),
    }
}

fn pos(span: Span) -> Pos {
    Pos {
        line: span.line,
        col: span.col,
    }
}

fn at(value: Value, span: Span) -> Item {
    Item {
        value,
        at: pos(span),
    }
}

/// The components and blobs `lines` set, as an entity table: `Component.field = value` lines as
/// `{ Component = { field = value } }`, a bare `Component` as `Component = {}`, `key = value`
/// as a blob and `-key` in `without`. A later line for the same field wins.
pub(crate) fn components_of(registry: &Registry, lines: &[Line]) -> Table {
    let mut t = Table::new();
    let mut without = Vec::new();
    for l in lines {
        let after = l.key.find("::").map_or(0, |i| i + 2);
        let (name, field) = match l.key[after..].find('.') {
            Some(i) => (&l.key[..after + i], Some(&l.key[after + i + 1..])),
            None => (l.key.as_str(), None),
        };
        match (&l.op, field) {
            (Op::Remove, _) => without.push(at(Value::String(l.key.clone()), l.span)),
            (Op::Set(v), None) => t.insert(name, value(v, None, l.span)),
            (op, field) => {
                if t.get(name).and_then(Item::as_table).is_none() {
                    t.insert(name, at(Value::Table(Table::new()), l.span));
                }
                if let (Op::Set(v), Some(field)) = (op, field) {
                    let f = field_desc(registry, name, field);
                    let Value::Table(c) = &mut t.get_mut(name).unwrap().value else {
                        unreachable!("made a table above")
                    };
                    c.insert(field, value(v, f.as_ref(), l.span));
                }
            }
        }
    }
    if !without.is_empty() {
        t.insert("without", Item::new(Value::Array(without)));
    }
    t
}

/// The part sections of an import description as entries: `[entity <name> parent=… use=…]` as
/// a table with those keys and its lines' components, `[remove <path>]` as
/// `{ name = "<path>", removed = true }`.
pub(crate) fn entries_of(registry: &Registry, sections: &[Section]) -> Vec<Item> {
    let mut out = Vec::new();
    for s in sections {
        let mut t = Table::new();
        if let Some(name) = &s.name {
            t.insert("name", at(Value::String(name.clone()), s.span));
        }
        if s.kind == "remove" {
            t.insert("removed", at(Value::Bool(true), s.span));
        }
        for (k, v) in &s.attrs {
            t.insert(k.clone(), value(v, None, s.span));
        }
        for (k, v) in components_of(registry, &s.lines).iter() {
            t.insert(k.name.clone(), v.clone());
        }
        out.push(at(Value::Table(t), s.span));
    }
    out
}

/// The field a line names, when the Registry knows its component by its full or short name.
fn field_desc(registry: &Registry, component: &str, field: &str) -> Option<FieldDesc> {
    let mut found = registry
        .components()
        .filter(|(_, d)| d.name == component || d.name.rsplit("::").next() == Some(component));
    let (_, desc) = found.next()?;
    desc.fields.iter().find(|f| f.name == field).cloned()
}

/// A `.luna` value as the model: units converted to the field's, colours to its channels,
/// words as strings, references as their text and bytes as `{ base64 = "…" }`.
fn value(v: &luna_format::Value, f: Option<&FieldDesc>, span: Span) -> Item {
    use luna_format::Value as V;
    let float = |x: f64| match f.map(|f| f.kind) {
        Some(ScalarKind::F32 | ScalarKind::F64) | None => Value::Float(Float::new(x)),
        Some(_) => Value::Int(x.round() as i64),
    };
    let v = match v {
        V::Bool(b) => Value::Bool(*b),
        V::Int(i) => Value::Int(*i),
        V::Float { text, value } => Value::Float(Float {
            value: *value,
            text: Some(text.as_str().into()),
        }),
        V::Number { .. } => match f.map(|f| &f.hint) {
            Some(FieldHint::Unit(u)) => match v.number_in(u.name()) {
                Ok(x) => float(x),
                Err(_) => Value::String(v.to_text()),
            },
            // The reader says which number to write.
            _ => Value::String(v.to_text()),
        },
        V::None => Value::String(String::new()),
        V::Word(w) | V::Str(w) | V::Text(w) => Value::String(w.clone()),
        V::Color(bytes, _) => {
            let linear = matches!(f.map(|f| &f.hint), Some(FieldHint::Color { linear: true }));
            let n = f.map_or(4, |f| f.count as usize).min(4);
            let xs = (0..n).map(|k| {
                let x = channel(bytes[k], linear && k < 3);
                Item::new(Value::Float(Float::new(x as f64)))
            });
            Value::Array(xs.collect())
        }
        V::Tuple(xs) | V::List(xs) => Value::Array(xs.iter().map(|x| value(x, f, span)).collect()),
        V::Map(kv) => {
            let mut t = Table::new();
            for (k, x) in kv {
                t.insert(k.clone(), value(x, None, span));
            }
            Value::Table(t)
        }
        V::Local(n) => Value::String(format!("&{n}")),
        V::Asset { path, id, part } => {
            let mut s = format!("@{path}");
            if let Some(id) = id {
                s.push('#');
                s.push_str(id);
            }
            if let Some(part) = part {
                s.push(':');
                s.push_str(part);
            }
            Value::String(s)
        }
        V::Bytes(b) => crate::text::base64_item(b).value,
    };
    at(v, span)
}

/// `@path#id`, the text of a reference to asset `id` at `path`.
pub(crate) fn reference(path: &str, id: u64) -> luna_format::Value {
    luna_format::Value::Asset {
        path: path.to_string(),
        id: Some(AssetId { id }.to_string()),
        part: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section the extraction appends must read back as the record that replaces the part:
    /// the writer and the reader agree on the name prefix, the attribute and the quoting.
    #[test]
    fn a_part_section_written_by_the_format_reads_back_as_a_use_record() {
        let id = luna_data::AssetId::new_random(|_| false);
        let to = reference("paint/red.material.toml", id.bits());
        let text = part_use_section("lid", to.clone());
        assert_eq!(
            text,
            format!("[entity {PART_SECTION_ROOT}lid use={}]\n", to.to_text()),
            "one section, written the way the format writes one"
        );

        let doc = luna_format::parse(&text).expect("the text it wrote");
        let used = crate::import::used(&doc.sections);
        assert_eq!(used.len(), 1, "the reader takes it back: {text}");
        assert_eq!(used[0].0, "lid");
        assert!(matches!(used[0].1.part.as_str(), ""));
        assert_eq!(used[0].1.path, "paint/red.material.toml");
    }
}
