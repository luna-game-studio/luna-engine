//! The canonical writer: one blank line between sections, single spaces around `=`, long
//! bracketed values one element per line, comments kept where they were.

use std::fmt::Write as _;

use crate::value::{base64_encode, float_text, is_bare_asset_path};
use crate::{Document, Op, Value};

/// Lines longer than this many characters break a bracketed value into one element per line.
pub const WIDTH: usize = 100;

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
            let _ = write!(out, " {k}=");
            inline(v, &mut out);
        }
        out.push(']');
        end(&mut out, &s.comment);
        for l in &s.lines {
            comments(&mut out, &l.comments);
            match &l.op {
                Op::Add => out.push_str(&l.key),
                Op::Remove => {
                    out.push('-');
                    out.push_str(&l.key);
                }
                Op::Set(Value::Text(t)) if t.ends_with('\n') => {
                    let _ = writeln!(out, "{} = \"\"\"", l.key);
                    for line in t[..t.len() - 1].split('\n') {
                        if !line.is_empty() {
                            out.push_str("    ");
                            out.push_str(line);
                        }
                        out.push('\n');
                    }
                    out.push_str("    \"\"\"");
                }
                Op::Set(v) => {
                    let start = out.len();
                    let _ = write!(out, "{} = ", l.key);
                    inline(v, &mut out);
                    let len = out[start..].chars().count()
                        + l.comment.as_ref().map_or(0, |c| c.chars().count() + 3);
                    if len > WIDTH {
                        out.truncate(start);
                        broken(&l.key, v, &mut out);
                    }
                }
            }
            end(&mut out, &l.comment);
        }
        comments(&mut out, &s.end_comments);
    }
    out
}

/// `key = value` with a non-empty tuple, list or map one element per line.
fn broken(key: &str, v: &Value, out: &mut String) {
    let _ = write!(out, "{key} = ");
    match v {
        Value::Tuple(xs) | Value::List(xs) if !xs.is_empty() => {
            let (open, close) = if matches!(v, Value::Tuple(_)) {
                ('(', ')')
            } else {
                ('[', ']')
            };
            out.push(open);
            out.push('\n');
            for x in xs {
                out.push_str("    ");
                inline(x, out);
                out.push_str(",\n");
            }
            out.push(close);
        }
        Value::Map(kv) if !kv.is_empty() => {
            out.push_str("{\n");
            for (k, x) in kv {
                let _ = write!(out, "    {k} = ");
                inline(x, out);
                out.push_str(",\n");
            }
            out.push('}');
        }
        _ => inline(v, out),
    }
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

pub(crate) fn inline(v: &Value, out: &mut String) {
    match v {
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Value::Float { text, .. } => out.push_str(text),
        Value::Number { value, unit } => {
            out.push_str(&float_text(*value));
            out.push_str(unit);
        }
        Value::None => out.push_str("none"),
        Value::Word(w) => out.push_str(w),
        Value::Str(s) | Value::Text(s) => quote(s, out),
        Value::Color(c, alpha) => {
            out.push('#');
            for b in &c[..if *alpha { 4 } else { 3 }] {
                let _ = write!(out, "{b:02x}");
            }
        }
        Value::Tuple(xs) | Value::List(xs) => {
            let (open, close) = if matches!(v, Value::Tuple(_)) {
                ('(', ')')
            } else {
                ('[', ']')
            };
            out.push(open);
            for (i, x) in xs.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                inline(x, out);
            }
            out.push(close);
        }
        Value::Map(kv) => {
            out.push('{');
            for (i, (k, x)) in kv.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{k} = ");
                inline(x, out);
            }
            out.push('}');
        }
        Value::Local(p) => {
            out.push('&');
            out.push_str(p);
        }
        Value::Asset { path, id, part } => {
            out.push('@');
            if is_bare_asset_path(path) {
                out.push_str(path);
            } else {
                quote(path, out);
            }
            if let Some(id) = id {
                out.push('#');
                out.push_str(id);
            }
            if let Some(part) = part {
                out.push(':');
                out.push_str(part);
            }
        }
        Value::Bytes(b) => {
            out.push_str("base64\"");
            out.push_str(&base64_encode(b));
            out.push('"');
        }
    }
}

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
