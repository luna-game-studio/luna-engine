//! Edits of an existing file through `toml_edit`: what an edit does not change stays byte for
//! byte, comments and layout included. New keys and entries are written in the canonical form
//! and go after the last kept key or entry that comes before them in the new model.

use std::collections::HashMap;

use toml_edit::{ArrayOfTables, DocumentMut, InlineTable, TableLike};

use crate::toml::{Lines, Width};
use crate::write::{self, body, header, inline};
use crate::{Diagnostic, Item, Pos, Table, Value};

type TItem = toml_edit::Item;
type TValue = toml_edit::Value;

/// An existing file being edited.
pub struct Edit {
    doc: DocumentMut,
    width: Width,
}

/// Where a key is, which decides the form of new text for it.
#[derive(Clone, Copy)]
enum At {
    /// A top-level key: a header, or `[[…]]` entries.
    Root,
    /// A key of a header's table: one line, or dotted lines.
    Body,
    /// A key inside an inline table: a value.
    Inline,
}

/// Each key's place in the edited table: a kept key's place in the file, a new key's after the
/// last kept key before it in the new model.
type Rank = HashMap<String, (usize, usize)>;

impl Edit {
    /// Opens `text` for edits that compare and write floats at `width`.
    pub fn open(text: &str, width: Width) -> Result<Edit, Vec<Diagnostic>> {
        let doc = text.parse::<DocumentMut>().map_err(|e| {
            let at = e
                .span()
                .map_or(Pos::NONE, |s| Lines::new(text).pos(s.start));
            vec![Diagnostic::new(at, e.message().trim_end())]
        })?;
        Ok(Edit { doc, width })
    }

    /// The file's text now.
    pub fn text(&self) -> String {
        self.doc.to_string()
    }

    /// The written value at this path, including formatting inside the value.
    pub fn value_source(&self, path: &[&str]) -> Option<String> {
        let mut item = self.doc.as_item();
        for step in path {
            item = match step.parse::<usize>() {
                Ok(i) if item.is_array_of_tables() || item.is_array() => item.get(i)?,
                _ => item.get(*step)?,
            };
        }
        let mut value = item.as_value()?.clone();
        value.decor_mut().clear();
        Some(value.to_string())
    }

    /// Replaces an existing value with its written representation, keeping the key and its
    /// surrounding whitespace and comments.
    pub fn restore_value_source(&mut self, path: &[&str], source: &str) -> Result<(), String> {
        let old = walk(self.doc.as_item_mut(), path)?
            .as_value_mut()
            .ok_or_else(|| format!("the path {} holds no value", path.join(".")))?;
        let mut value: TValue = source
            .parse()
            .map_err(|why: toml_edit::TomlError| why.to_string())?;
        *value.decor_mut() = old.decor().clone();
        *old = value;
        Ok(())
    }

    /// Edits the file into `new`: tables key by key, arrays of tables entry by entry matched by
    /// their `name`, the entries then put in the new order with their comments. A number whose
    /// text reads as the new value at the edit's width is kept as written.
    pub fn apply(&mut self, new: &Table) {
        let root = self.doc.as_table_mut();
        if let Some(rank) = keys(root, new, At::Root, self.width) {
            root.sort_values_by(|a, _, b, _| place(&rank, a).cmp(&place(&rank, b)));
        }
    }

    /// Sets the value at `path`, following keys or array indices to its table.
    /// A new key goes at the end of its table.
    pub fn set(&mut self, path: &[&str], item: &Item) -> Result<(), String> {
        let (last, parents) = path.split_last().ok_or("an empty path")?;
        let at = match parents {
            [] => At::Root,
            _ => At::Body,
        };
        let parent = walk(self.doc.as_item_mut(), parents)?;
        if let Some(t) = parent.as_inline_table_mut() {
            let close = closing(t);
            if put(t, last, item, At::Inline, self.width) {
                tidy(t, close);
            }
            return Ok(());
        }
        let t = parent
            .as_table_like_mut()
            .ok_or_else(|| format!("`{}` is no table", parents.join(".")))?;
        put(t, last, item, at, self.width);
        Ok(())
    }

    /// Removes the key or entry at `path`, with the comments attached to it; false when there
    /// is none.
    pub fn remove(&mut self, path: &[&str]) -> bool {
        let Some((last, parents)) = path.split_last() else {
            return false;
        };
        let Ok(parent) = walk(self.doc.as_item_mut(), parents) else {
            return false;
        };
        if let (Some(a), Ok(i)) = (parent.as_array_of_tables_mut(), last.parse::<usize>()) {
            let there = i < a.len();
            if there {
                a.remove(i);
            }
            return there;
        }
        if let Some(t) = parent.as_inline_table_mut() {
            let close = closing(t);
            let removed = t.remove(last).is_some();
            tidy(t, close);
            return removed;
        }
        parent
            .as_table_like_mut()
            .is_some_and(|t| t.remove(last).is_some())
    }

    /// Appends an entry to the array of tables `key` (`[[entity]]`), in the canonical form.
    pub fn push_entry(&mut self, key: &str, entry: &Table) -> Result<(), String> {
        let t = new_entry(key, entry, self.width);
        let root = self.doc.as_table_mut();
        match root.get_mut(key) {
            Some(TItem::ArrayOfTables(a)) => a.push(t),
            Some(_) => return Err(format!("`{key}` is no array of tables")),
            None => {
                let mut a = ArrayOfTables::new();
                a.push(t);
                root.insert(key, TItem::ArrayOfTables(a));
            }
        }
        Ok(())
    }
}

fn walk<'a>(mut item: &'a mut TItem, path: &[&str]) -> Result<&'a mut TItem, String> {
    for step in path {
        item = match step.parse::<usize>() {
            Ok(i) if item.is_array_of_tables() || item.is_array() => item.get_mut(i),
            _ => item.get_mut(*step),
        }
        .ok_or_else(|| format!("the file has no `{}`", path.join(".")))?;
    }
    Ok(item)
}

fn place(rank: &Rank, key: &toml_edit::Key) -> (usize, usize) {
    rank.get(key.get()).copied().unwrap_or((usize::MAX, 0))
}

/// Edits `old`'s keys into `new`'s: drops the keys `new` lacks, edits kept ones in place and
/// adds new ones. Returns the order to sort by when a key went or came.
fn keys(old: &mut dyn TableLike, new: &Table, at: At, w: Width) -> Option<Rank> {
    let gone: Vec<String> = old
        .iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| new.get(k).is_none())
        .collect();
    for k in &gone {
        old.remove(k);
    }
    let order: HashMap<String, usize> = old
        .iter()
        .enumerate()
        .map(|(i, (k, _))| (k.to_string(), i))
        .collect();
    let mut rank = Rank::new();
    let mut kept = 0;
    let mut added = false;
    for (i, (k, item)) in new.iter().enumerate() {
        let place = match order.get(&k.name) {
            Some(&p) => {
                kept = p + 1;
                (kept, 0)
            }
            None => (kept, i + 1),
        };
        added |= put(old, &k.name, item, at, w);
        rank.insert(k.name.clone(), place);
    }
    (added || !gone.is_empty()).then_some(rank)
}

/// Edits `key` into `item`, or adds it at the end; true when it was added.
fn put(t: &mut dyn TableLike, key: &str, item: &Item, at: At, w: Width) -> bool {
    match t.get_mut(key) {
        Some(old) => {
            edit(old, key, item, at, w);
            false
        }
        None => {
            t.insert(key, fresh(key, item, at, w));
            true
        }
    }
}

fn edit(old: &mut TItem, key: &str, new: &Item, at: At, w: Width) {
    if let Value::Table(n) = &new.value {
        if let Some(t) = old.as_table_mut() {
            if let Some(rank) = keys(t, n, At::Body, w) {
                t.sort_values_by(|a, _, b, _| place(&rank, a).cmp(&place(&rank, b)));
            }
            return;
        }
        if let Some(t) = old.as_inline_table_mut() {
            let close = closing(t);
            if let Some(rank) = keys(t, n, At::Inline, w) {
                t.sort_values_by(|a, _, b, _| place(&rank, a).cmp(&place(&rank, b)));
                tidy(t, close);
            }
            return;
        }
    }
    if let (Some(a), Value::Array(n)) = (old.as_array_of_tables_mut(), &new.value)
        && n.iter().all(|e| e.as_table().is_some())
    {
        entries(a, key, n, w);
        return;
    }
    if let Some(v) = old.as_value()
        && same(v, &new.value, w)
    {
        return;
    }
    if let (Some(a), Value::Array(n)) = (old.as_array_mut(), &new.value)
        && a.len() == n.len()
        && (a.iter().all(TValue::is_str) && n.iter().all(|item| item.as_str().is_some())
            || a.iter().any(|value| {
                value
                    .decor()
                    .prefix()
                    .and_then(toml_edit::RawString::as_str)
                    .is_some_and(|s| s.contains('#'))
                    || value
                        .decor()
                        .suffix()
                        .and_then(toml_edit::RawString::as_str)
                        .is_some_and(|s| s.contains('#'))
            }))
    {
        for (old, item) in a.iter_mut().zip(n) {
            if !same(old, &item.value, w) {
                let mut value: TValue = inline(item, w).parse().expect("written text reads back");
                *value.decor_mut() = old.decor().clone();
                *old = value;
            }
        }
        return;
    }
    let mut fresh = fresh(key, new, at, w);
    if let (Some(v), Some(f)) = (old.as_value(), fresh.as_value_mut()) {
        *f.decor_mut() = v.decor().clone();
    }
    *old = fresh;
}

/// Edits the entries of an array of tables into `new`'s: matched by `name`, kept entries are
/// edited key by key, unmatched ones go with their comments, and the kept ones take the slots
/// in the file the kept ones held, in the new order. A new entry follows the one before it.
fn entries(old: &mut ArrayOfTables, key: &str, new: &[Item], w: Width) {
    let name = |t: &Table| t.get("name").and_then(Item::as_str).map(str::to_string);
    let wanted: HashMap<String, ()> = new
        .iter()
        .filter_map(|n| name(n.as_table()?))
        .map(|n| (n, ()))
        .collect();
    let mut kept: HashMap<String, toml_edit::Table> = HashMap::new();
    let mut slots = Vec::new();
    for t in std::mem::take(old) {
        let Some(n) = t.get("name").and_then(TItem::as_str).map(str::to_string) else {
            continue;
        };
        if wanted.contains_key(&n) && !kept.contains_key(&n) {
            slots.extend(t.position());
            kept.insert(n, t);
        }
    }
    slots.sort();
    let mut slots = slots.into_iter();
    for n in new {
        let n = n.as_table().expect("entries are tables");
        let t = match name(n).and_then(|k| kept.remove(&k)) {
            Some(mut t) => {
                if let Some(rank) = keys(&mut t, n, At::Body, w) {
                    t.sort_values_by(|a, _, b, _| place(&rank, a).cmp(&place(&rank, b)));
                }
                if t.position().is_some() {
                    t.set_position(slots.next());
                }
                t
            }
            None => new_entry(key, n, w),
        };
        old.push(t);
    }
}

/// Whether the file's value reads as `new`: numbers compare by value at `w`, an `f32` field's
/// text parsed as an `f32`.
fn same(old: &TValue, new: &Value, w: Width) -> bool {
    let raw = |f: &toml_edit::Formatted<f64>| {
        f.as_repr()
            .and_then(|r| r.as_raw().as_str())
            .map(|t| t.replace('_', ""))
    };
    match (old, new) {
        (TValue::String(s), Value::String(n)) => s.value() == n,
        (TValue::Boolean(b), Value::Bool(n)) => b.value() == n,
        (TValue::Integer(i), Value::Int(n)) => i.value() == n,
        // A float with text was written at its own width (an f64 field's), whatever the file's.
        (TValue::Integer(i), Value::Float(f)) => {
            number(*i.value() as f64, None, f.value, wide(f, w))
        }
        (TValue::Float(x), Value::Float(f)) => number(*x.value(), raw(x), f.value, wide(f, w)),
        (TValue::Float(x), Value::Int(n)) => number(*x.value(), raw(x), *n as f64, w),
        (TValue::Array(a), Value::Array(n)) => {
            a.len() == n.len() && a.iter().zip(n).all(|(o, n)| same(o, &n.value, w))
        }
        _ => false,
    }
}

fn wide(f: &crate::Float, w: Width) -> Width {
    if f.text.is_some() { Width::F64 } else { w }
}

fn number(old: f64, text: Option<String>, new: f64, w: Width) -> bool {
    match w {
        Width::F32 => {
            let old = text
                .and_then(|t| t.parse::<f32>().ok())
                .unwrap_or(old as f32);
            let new = new as f32;
            old.to_bits() == new.to_bits() || (old.is_nan() && new.is_nan())
        }
        Width::F64 => old.to_bits() == new.to_bits() || (old.is_nan() && new.is_nan()),
    }
}

/// `key = item` as new canonical text for where it goes.
fn fresh(key: &str, item: &Item, at: At, w: Width) -> TItem {
    let text = match at {
        At::Inline => {
            return TItem::Value(inline(item, w).parse().expect("written text reads back"));
        }
        At::Body => {
            let mut text = String::new();
            body(&mut text, &write::key(key), item, w);
            text
        }
        At::Root => {
            let mut t = Table::new();
            t.insert(key, item.clone());
            write::write(&t, w)
        }
    };
    let mut doc: DocumentMut = text.parse().expect("written text reads back");
    let mut item = doc.as_table_mut().remove(key).expect("the written key");
    loosen(&mut item);
    item
}

fn new_entry(key: &str, entry: &Table, w: Width) -> toml_edit::Table {
    let mut text = String::new();
    header(&mut text, &[key], entry, true, w);
    let mut doc: DocumentMut = text.parse().expect("written text reads back");
    let mut item = doc.as_table_mut().remove(key).expect("the written entry");
    loosen(&mut item);
    let a = item.as_array_of_tables_mut().expect("an entry");
    a.remove(0)
}

/// Drops the positions and header decoration new text got in its own small document, so its
/// tables print after the table before them, each after a blank line.
fn loosen(item: &mut TItem) {
    let tables: Vec<&mut toml_edit::Table> = match item {
        TItem::Table(t) => vec![t],
        TItem::ArrayOfTables(a) => a.iter_mut().collect(),
        _ => return,
    };
    for t in tables {
        t.set_position(None);
        t.decor_mut().clear();
        for (_, v) in t.iter_mut() {
            loosen(v);
        }
    }
}

/// The space before an inline table's closing brace.
fn closing(t: &InlineTable) -> Option<String> {
    let (_, last) = t.iter().last()?;
    last.decor().suffix()?.as_str().map(str::to_string)
}

/// Puts the space before the closing brace back after the last field, once a field was added
/// or removed, and takes it off the others.
fn tidy(t: &mut InlineTable, close: Option<String>) {
    let n = t.len();
    for (i, (_, v)) in t.iter_mut().enumerate() {
        let suffix = v.decor().suffix().and_then(|s| s.as_str());
        let blank = suffix.is_none_or(|s| s.trim().is_empty() && !s.contains('\n'));
        if !blank {
            continue;
        }
        if i + 1 < n {
            v.decor_mut().set_suffix("");
        } else if let Some(close) = &close {
            v.decor_mut().set_suffix(close.clone());
        }
    }
}
