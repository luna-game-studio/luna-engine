use std::collections::HashMap;
use std::path::Path;
use std::{fs, io};

use serde::Serialize;
use serde_json::Value;

use luna_app::CapabilityDesc;

/// One searchable piece of a markdown file: the lead (H1 and intro) or one H2/H3 section.
pub struct Section {
    /// `doc:<path>#<slug>`
    pub id: String,
    /// Heading breadcrumb, e.g. `Rendering > Deferred pass > Light pass`.
    pub title: String,
    /// The section's markdown, starting with its heading line.
    pub text: String,
}

/// Every `*.md` under `docs_dir` (paths relative to it) plus `GLOSSARY.md` next to `docs_dir`.
pub fn load_corpus(docs_dir: &Path) -> io::Result<Vec<Section>> {
    let mut files = Vec::new();
    collect_markdown(docs_dir, docs_dir, &mut files)?;
    files.sort();
    let glossary = docs_dir.join("../GLOSSARY.md");
    if glossary.is_file() {
        files.push(("GLOSSARY.md".to_string(), glossary));
    }
    let mut sections = Vec::new();
    for (rel, path) in files {
        sections.extend(split_markdown(&rel, &fs::read_to_string(path)?));
    }
    Ok(sections)
}

fn collect_markdown(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, std::path::PathBuf)>,
) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_markdown(root, &path, out)?;
        } else if path.extension().is_some_and(|e| e == "md") {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.push((rel, path));
        }
    }
    Ok(())
}

pub fn split_markdown(path: &str, markdown: &str) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut slugs = HashMap::new();
    let mut h1: Option<String> = None;
    let mut h2: Option<String> = None;
    // Breadcrumb of the section being collected; empty while in the lead.
    let mut crumbs: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut fence = false;

    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = !fence;
        }
        match (!fence).then(|| heading(line)).flatten() {
            Some((1, title)) if h1.is_none() && crumbs.is_empty() => h1 = Some(title),
            Some((level @ (2 | 3), title)) => {
                push_section(
                    &mut sections,
                    &mut slugs,
                    path,
                    h1.as_deref(),
                    &crumbs,
                    &text,
                );
                text.clear();
                if level == 2 {
                    h2 = Some(title.clone());
                    crumbs = vec![title];
                } else {
                    crumbs = h2.iter().cloned().chain([title]).collect();
                }
            }
            _ => {}
        }
        text.push_str(line);
        text.push('\n');
    }
    push_section(
        &mut sections,
        &mut slugs,
        path,
        h1.as_deref(),
        &crumbs,
        &text,
    );
    sections
}

fn push_section(
    sections: &mut Vec<Section>,
    slugs: &mut HashMap<String, usize>,
    path: &str,
    h1: Option<&str>,
    crumbs: &[String],
    text: &str,
) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let own = crumbs.last().map(String::as_str).or(h1).unwrap_or("top");
    let mut slug = slugify(own);
    let seen = slugs.entry(slug.clone()).or_insert(0);
    if *seen > 0 {
        slug = format!("{slug}-{seen}");
    }
    *seen += 1;
    let title = h1
        .into_iter()
        .chain(crumbs.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" > ");
    sections.push(Section {
        id: format!("doc:{path}#{slug}"),
        title: if title.is_empty() {
            path.to_string()
        } else {
            title
        },
        text: text.to_string(),
    });
}

fn heading(line: &str) -> Option<(usize, String)> {
    let level = line.chars().take_while(|&c| c == '#').count();
    let rest = &line[level..];
    if !(1..=6).contains(&level) || !rest.starts_with(' ') {
        return None;
    }
    Some((level, rest.trim().trim_end_matches('#').trim().to_string()))
}

fn slugify(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// Lowercase terms: alphanumeric runs split at `.`, `_`, `-` and camelCase; CJK runs become
/// overlapping character bigrams (a lone CJK character stays a unigram).
pub fn tokenize(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut word = String::new();
    let mut cjk: Vec<char> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        if is_cjk(c) {
            flush_word(&mut word, &mut out);
            cjk.push(c);
            continue;
        }
        flush_cjk(&mut cjk, &mut out);
        if !c.is_alphanumeric() {
            flush_word(&mut word, &mut out);
            continue;
        }
        if c.is_uppercase() && i > 0 {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower) {
                flush_word(&mut word, &mut out);
            }
        }
        word.extend(c.to_lowercase());
    }
    flush_word(&mut word, &mut out);
    flush_cjk(&mut cjk, &mut out);
    out
}

fn flush_word(word: &mut String, out: &mut Vec<String>) {
    if !word.is_empty() {
        out.push(std::mem::take(word));
    }
}

fn flush_cjk(run: &mut Vec<char>, out: &mut Vec<String>) {
    match run.len() {
        0 => {}
        1 => out.push(run[0].to_string()),
        _ => out.extend(run.windows(2).map(|w| w.iter().collect())),
    }
    run.clear();
}

fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}' | '\u{ac00}'..='\u{d7af}' | '\u{20000}'..='\u{2ffff}')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Capability,
    Doc,
}

#[derive(Clone, Debug, Serialize)]
pub struct Hit {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// A capability's summary, or the first doc line that mentions a query term (≤160 chars).
    pub summary: String,
    pub score: f64,
}

struct Entry {
    id: String,
    kind: Kind,
    /// The owning module's name; empty for doc sections.
    module: String,
    title: String,
    /// Capability summary, or the doc section text the snippet is cut from.
    summary: String,
    /// Field-boosted term frequencies.
    tf: HashMap<String, f64>,
    len: f64,
}

/// BM25 over doc sections and capability catalog entries, with per-field boosts.
pub struct Index {
    entries: Vec<Entry>,
    df: HashMap<String, usize>,
    avg_len: f64,
}

const ID_BOOST: f64 = 3.0;
const TITLE_BOOST: f64 = 3.0;
const KEYWORD_BOOST: f64 = 2.0;
const SUMMARY_BOOST: f64 = 2.0;
const PARAM_BOOST: f64 = 1.5;
const BODY_BOOST: f64 = 1.0;
const K1: f64 = 1.2;
const B: f64 = 0.75;
const SNIPPET_CHARS: usize = 160;

impl Index {
    pub fn new(sections: &[Section], capabilities: &[CapabilityDesc]) -> Self {
        let mut entries = Vec::new();
        for s in sections {
            let mut e = Entry::new(&s.id, Kind::Doc, &s.title, &s.text);
            e.add(&s.id, ID_BOOST);
            e.add(&s.title, TITLE_BOOST);
            e.add(&s.text, BODY_BOOST);
            entries.push(e);
        }
        for c in capabilities {
            let mut e = Entry::new(&c.id, Kind::Capability, &c.title, &c.summary);
            e.module = c.module.clone();
            e.add(&c.id, ID_BOOST);
            e.add(&c.title, TITLE_BOOST);
            e.add(&c.keywords.join(" "), KEYWORD_BOOST);
            e.add(&c.summary, SUMMARY_BOOST);
            let mut params = String::new();
            schema_params(&c.input_schema, &mut params);
            e.add(&params, PARAM_BOOST);
            e.add(&c.description, BODY_BOOST);
            entries.push(e);
        }
        let mut df = HashMap::new();
        for e in &entries {
            for term in e.tf.keys() {
                *df.entry(term.clone()).or_insert(0) += 1;
            }
        }
        let avg_len = entries.iter().map(|e| e.len).sum::<f64>() / entries.len().max(1) as f64;
        Index {
            entries,
            df,
            avg_len,
        }
    }

    /// All matching entries, best first. An exact id or title match always ranks first.
    /// `module` keeps only capabilities of that module name or area.
    pub fn search(&self, query: &str, kind: Option<Kind>, module: Option<&str>) -> Vec<Hit> {
        let mut terms = tokenize(query);
        terms.sort();
        terms.dedup();
        let exact = query.trim().to_lowercase();
        let n = self.entries.len() as f64;

        let mut scored: Vec<(bool, f64, &Entry)> = Vec::new();
        for e in &self.entries {
            if kind.is_some_and(|k| k != e.kind) {
                continue;
            }
            if let Some(m) = module
                && (e.kind != Kind::Capability
                    || (e.module != m && e.id.split('.').next() != Some(m)))
            {
                continue;
            }
            let mut score = 0.0;
            for t in &terms {
                let Some(&tf) = e.tf.get(t) else { continue };
                let df = self.df[t] as f64;
                let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
                score += idf * tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * e.len / self.avg_len));
            }
            let is_exact = e.id.to_lowercase() == exact || e.title.to_lowercase() == exact;
            if score > 0.0 || is_exact {
                scored.push((is_exact, score, e));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)));
        scored
            .into_iter()
            .map(|(_, score, e)| Hit {
                id: e.id.clone(),
                kind: e.kind,
                title: e.title.clone(),
                summary: match e.kind {
                    Kind::Capability => e.summary.clone(),
                    Kind::Doc => snippet(&e.summary, &terms),
                },
                score: (score * 1000.0).round() / 1000.0,
            })
            .collect()
    }
}

impl Entry {
    fn new(id: &str, kind: Kind, title: &str, summary: &str) -> Self {
        Entry {
            id: id.into(),
            kind,
            module: String::new(),
            title: title.into(),
            summary: summary.into(),
            tf: HashMap::new(),
            len: 0.0,
        }
    }

    fn add(&mut self, text: &str, boost: f64) {
        for t in tokenize(text) {
            *self.tf.entry(t).or_insert(0.0) += boost;
            self.len += boost;
        }
    }
}

/// Parameter names and descriptions from a JSON Schema, walked through nested properties.
fn schema_params(schema: &Value, out: &mut String) {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return;
    };
    for (name, prop) in props {
        out.push_str(name);
        out.push(' ');
        if let Some(d) = prop.get("description").and_then(Value::as_str) {
            out.push_str(d);
            out.push(' ');
        }
        schema_params(prop, out);
        if let Some(items) = prop.get("items") {
            schema_params(items, out);
        }
    }
}

/// The first non-heading line that contains a query term, else the first non-heading line.
fn snippet(text: &str, terms: &[String]) -> String {
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'));
    let first = lines.clone().next().unwrap_or("");
    let line = lines
        .find(|l| {
            let lt = tokenize(l);
            terms.iter().any(|t| lt.contains(t))
        })
        .unwrap_or(first);
    if line.chars().count() <= SNIPPET_CHARS {
        line.to_string()
    } else {
        line.chars().take(SNIPPET_CHARS - 1).chain(['…']).collect()
    }
}
