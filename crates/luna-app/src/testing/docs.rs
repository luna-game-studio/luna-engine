//! The docs check.

use std::collections::BTreeSet;

use luna_ecs::{FieldHint, Registry};
use serde::Serialize;
use serde_json::{Value, json};

#[cfg(not(target_arch = "wasm32"))]
use crate::DocEntry;
use crate::docs::is_cjk;
use crate::{App, CORE, reflect};

/// What `check_docs` reports about a module's translations without failing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocsReport {
    pub translations: Vec<TranslationState>,
}

/// An entry whose translation into `lang` is `missing`, `stale` (made from English that has
/// changed since) or `partial` (fresh, but without a field whose English has text), with the
/// `source` its English hashes to now.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TranslationState {
    pub module: String,
    pub lang: String,
    pub id: String,
    pub state: String,
    pub source: String,
}

/// What `module` registered that needs a doc entry, as `(kind, id)`.
fn registered(app: &App, module: &str) -> Vec<(&'static str, String)> {
    let rec = app
        .modules
        .iter()
        .find(|r| r.manifest.name == module)
        .unwrap();
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let caps = app.capabilities.of_module(module);
    out.extend(caps.map(|d| ("capability", d.id.clone())));
    let (mut components, mut channels) = (rec.owned.components.clone(), rec.owned.channels.clone());
    let mut singletons = rec.singletons.clone();
    if module == CORE {
        // What every Registry registers before any module loads belongs to the core.
        let w = Registry::new();
        components.extend(w.components().map(|(_, d)| d.name.clone()));
        let ids = (0..).map_while(|i| w.channel_desc(luna_ecs::ChannelId(i)));
        channels.extend(ids.map(|d| d.record.name.clone()));
        singletons.extend(w.singletons().map(|(n, _)| n.to_string()));
    }
    out.extend(components.into_iter().map(|c| ("component", c)));
    out.extend(channels.into_iter().map(|c| ("channel", c)));
    out.extend(singletons.into_iter().map(|s| ("singleton", s)));
    out.extend(app.apis.entry_ids(module).into_iter().map(|e| ("api", e)));
    out
}

/// What a draft of a missing entry starts from.
fn descriptor(app: &App, kind: &str, id: &str) -> Value {
    let w = &app.registry;
    match kind {
        "capability" => app.capabilities.get(id).map(|d| d.to_json()),
        "component" => w
            .component_id_by_name(id)
            .and_then(|c| w.component_desc(c))
            .map(reflect::describe),
        "channel" => w
            .channel_id(id)
            .and_then(|c| w.channel_desc(c))
            .map(|d| reflect::describe(&d.record)),
        "singleton" => w.find_singleton(id).map(|e| {
            let comps = w.components().filter(|(c, _)| w.has(e, *c));
            json!({ "components": comps.map(|(_, d)| d.name.clone()).collect::<Vec<_>>() })
        }),
        _ => None,
    }
    .unwrap_or(Value::Null)
}

/// Checks `module`'s structured docs against the App from `make_app`, which must contain it:
/// every doc file parses; every capability, component, channel, singleton and API table entry
/// the module registers has an entry, and every entry of those kinds names one; `see_also` and
/// `refs` name loaded entries; `errors` use status names of the status table; operations have a
/// goal and steps; `invoke` examples run on a fresh App from `make_app`, and so do `eval`
/// examples, through `script.eval`, when that App has it (with eval on). For a static module,
/// the `*.luna` files in its doc directories are exactly the files it embeds.
///
/// With `LUNA_DOCS_DRAFT` set to a file path, each missing entry is appended to that file as one
/// JSON line `{module, kind, id, descriptor}` for `tools/docs_draft.py`.
///
/// Returns every problem found.
pub fn check_docs(make_app: impl Fn() -> App, module: &str) -> Result<DocsReport, Vec<String>> {
    let mut app = make_app();
    let Some(rec) = app.modules.iter().find(|r| r.manifest.name == module) else {
        return Err(vec![format!("no module named `{module}`")]);
    };
    let mut problems = Vec::new();
    let mut problem = |p: String| problems.push(format!("`{module}`: {p}"));
    let files: Vec<String> = match rec.manifest.build {
        crate::Build::Static => rec.module.docs().iter().map(|f| f.0.to_string()).collect(),
        _ => rec.manifest.docs.iter().cloned().collect(),
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let (crate::Build::Static, Some(dir)) = (rec.manifest.build, &rec.manifest.docs) {
        files_problems(dir, &rec.module.docs(), &mut problem);
    }
    let docs = app.docs.module(module);
    let (entries, errors, operation_files) = docs.map_or_else(Default::default, |d| {
        (d.entries.clone(), d.errors.clone(), d.files.clone())
    });
    errors.into_iter().for_each(&mut problem);
    #[cfg(not(target_arch = "wasm32"))]
    let report = docs.map_or_else(Vec::new, |d| translations(module, d, &mut problem));
    #[cfg(target_arch = "wasm32")]
    let report = Vec::new();
    let loaded: BTreeSet<String> = app
        .docs
        .modules()
        .flat_map(|(_, d)| d.entries.iter().map(|e| e.id.clone()))
        .collect();
    let mut needed = registered(&app, module);
    // A static module may register another crate's component or channel first (a query of its
    // systems); that crate's module documents it.
    let crates: BTreeSet<&str> = files.iter().filter_map(|f| f.split('/').nth(1)).collect();
    if rec.manifest.build == crate::Build::Static {
        needed.retain(|(k, id)| {
            !matches!(*k, "component" | "channel")
                || id.split_once("::").is_none_or(|(c, _)| crates.contains(c))
        });
    }

    let mut drafts = Vec::new();
    for (kind, id) in &needed {
        if !entries.iter().any(|e| e.id == *id && e.kind == *kind) {
            problem(format!("{kind} `{id}` has no doc entry"));
            let descriptor = descriptor(&app, kind, id);
            drafts.push(
                json!({ "module": module, "files": files, "kind": kind, "id": id,
                                "descriptor": descriptor }),
            );
        }
    }
    let evals = app.capabilities.get("script.eval").is_some();
    let w = &app.registry;
    let mut seen = BTreeSet::new();
    for e in &entries {
        let mut bad = |p: String| problem(format!("entry `{}`: {p}", e.id));
        if !seen.insert(&e.id) {
            bad("is listed twice".into());
        }
        if e.summary.chars().count() > 160 {
            bad("summary is longer than 160 characters".into());
        }
        for s in e.errors.iter().map(|x| &x.status) {
            if !luna_abi::status::ALL.iter().any(|(_, n)| n == s) {
                bad(format!("`{s}` is not a status"));
            }
        }
        for (what, ids) in [("see_also", &e.see_also), ("refs", &e.refs)] {
            for id in ids.iter().filter(|id| !loaded.contains(*id)) {
                bad(format!("{what} `{id}` is no loaded doc entry"));
            }
        }
        let checked = ["capability", "component", "channel", "singleton", "api"];
        let desc = match e.kind.as_str() {
            "component" => w
                .component_id_by_name(&e.id)
                .and_then(|c| w.component_desc(c)),
            "channel" => w
                .channel_id(&e.id)
                .and_then(|c| w.channel_desc(c))
                .map(|d| &d.record),
            _ => None,
        };
        let elsewhere = desc.is_some();
        if checked.contains(&e.kind.as_str())
            && !elsewhere
            && !needed.iter().any(|(k, id)| *k == e.kind && *id == e.id)
        {
            bad(format!(
                "no {} `{}` is registered by the module",
                e.kind, e.id
            ));
        }
        let fields = desc.into_iter().flat_map(|d| &d.fields);
        for (doc, f) in e
            .fields
            .iter()
            .filter(|f| !f.unit.is_empty())
            .filter_map(|doc| Some((doc, fields.clone().find(|f| f.name == doc.name)?)))
        {
            let declared = match f.hint {
                FieldHint::Unit(u) => Some(u.name()),
                _ => None,
            };
            if declared != Some(doc.unit.as_str()) {
                let declared = declared.map_or("no unit".into(), |u| format!("`{u}`"));
                bad(format!(
                    "field `{}` has unit `{}`, its descriptor {declared}",
                    doc.name, doc.unit
                ));
            }
        }
        if e.kind == "operation" && (e.goal.is_empty() || e.steps.is_empty()) {
            bad("an operation needs a goal and steps".into());
        }
        let file = operation_files.iter().find(|f| f.0 == e.id).map(|f| &f.1);
        for k in (e.keywords.iter()).filter(|k| e.kind == "operation" && k.chars().any(is_cjk)) {
            let to = file.map_or("its translation".into(), |f| {
                format!("the translation {f}.zh-Hans.md")
            });
            bad(format!("keyword `{k}` is not English; move it to {to}"));
        }
        for (n, ex) in e.examples.iter().enumerate() {
            let ran = match ex.lang.as_str() {
                "invoke" => run_invoke(&make_app, &ex.code),
                "eval" if evals => run_eval(&make_app, &ex.code),
                _ => continue,
            };
            if let Err(p) = ran {
                bad(format!("example {}: {p}", n + 1));
            }
        }
    }
    if let Ok(path) = std::env::var("LUNA_DOCS_DRAFT")
        && !drafts.is_empty()
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        drafts.iter().for_each(|d| writeln!(f, "{d}").unwrap());
    }
    if let Ok(path) = std::env::var("LUNA_DOCS_REPORT") {
        use std::io::Write;
        let lines: String = (report.iter())
            .map(|t| serde_json::to_string(t).unwrap() + "\n")
            .collect();
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        // One write, so the lines of checks running at once do not interleave.
        f.write_all(lines.as_bytes()).unwrap();
    }
    if problems.is_empty() {
        Ok(DocsReport {
            translations: report,
        })
    } else {
        Err(problems)
    }
}

/// Checks the translations of `module`'s operations and reports, for `zh-Hans` and every other
/// language the module ships, its operations whose translation is missing, stale or partial.
/// A translation fails without a summary or a `source`; a fresh one (its `source` the hash of
/// the English as it is now) also fails with a summary over 160 characters, another number of
/// steps or examples, example code other than the English's, or code spans or link targets
/// that differ from those of the English field it translates. A stale one is never compared.
#[cfg(not(target_arch = "wasm32"))]
fn translations(
    module: &str,
    docs: &crate::docs::Parsed,
    problem: &mut impl FnMut(String),
) -> Vec<TranslationState> {
    let operations: Vec<&DocEntry> = (docs.entries.iter())
        .filter(|e| e.kind == "operation")
        .collect();
    let mut langs = BTreeSet::from(["zh-Hans"]);
    langs.extend(docs.translations.iter().map(|t| t.lang.as_str()));
    let mut report = Vec::new();
    for lang in langs {
        for e in &operations {
            let source = crate::docs::source_of(e);
            let state = match docs.translation(&e.id, lang) {
                None => Some("missing"),
                Some(t) => {
                    let at = |line: u32| format!("{}:{line}:1", t.file);
                    if t.entry.summary.is_empty() {
                        problem(format!("{}: summary is missing", at(t.lines.front)));
                    }
                    if t.source.is_empty() {
                        problem(format!(
                            "{}: source is missing; the English hashes to \"{source}\"",
                            at(t.lines.front)
                        ));
                        None
                    } else if t.source != source {
                        Some("stale")
                    } else {
                        compare(e, t, problem);
                        partial(e, &t.entry).then_some("partial")
                    }
                }
            };
            report.extend(state.map(|state| TranslationState {
                module: module.to_string(),
                lang: lang.to_string(),
                id: e.id.clone(),
                state: state.to_string(),
                source,
            }));
        }
    }
    report
}

/// Whether fresh translation `t` of `e` leaves out a field whose English has text.
#[cfg(not(target_arch = "wasm32"))]
fn partial(e: &DocEntry, t: &DocEntry) -> bool {
    let titles = (e.examples.iter().enumerate())
        .any(|(n, x)| !x.title.is_empty() && t.examples.get(n).is_none_or(|y| y.title.is_empty()));
    (t.goal.is_empty() && !e.goal.is_empty())
        || (t.steps.is_empty() && !e.steps.is_empty())
        || (t.details.is_empty() && !e.details.is_empty())
        || titles
}

/// Compares fresh translation `t` with its English `e`.
#[cfg(not(target_arch = "wasm32"))]
fn compare(e: &DocEntry, t: &crate::docs::Translation, problem: &mut impl FnMut(String)) {
    let (tr, lines) = (&t.entry, &t.lines);
    let at = |line: u32| format!("{}:{line}:1", t.file);
    if tr.summary.chars().count() > 160 {
        problem(format!(
            "{}: summary is longer than 160 characters",
            at(lines.summary)
        ));
    }
    let mut fields = vec![(
        "the summary".to_string(),
        lines.summary,
        &e.summary,
        &tr.summary,
    )];
    let body = !tr.goal.is_empty() || !tr.steps.is_empty() || !tr.examples.is_empty();
    if body || !tr.details.is_empty() {
        fields.push(("the goal".into(), lines.goal, &e.goal, &tr.goal));
        let steps = e.steps.iter().zip(&tr.steps).zip(&lines.steps).enumerate();
        for (n, ((en, zh), line)) in steps {
            fields.push((format!("step {}", n + 1), *line, en, zh));
        }
        if tr.steps.len() != e.steps.len() {
            let line = lines.steps.first().copied().unwrap_or(lines.goal);
            let (n, m) = (tr.steps.len(), e.steps.len());
            problem(format!("{}: {n} steps; its English has {m}", at(line)));
        }
        fields.push(("the details".into(), lines.details, &e.details, &tr.details));
        let examples = e.examples.iter().zip(&tr.examples).zip(&lines.examples);
        for (n, ((en, zh), line)) in examples.enumerate() {
            fields.push((
                format!("example {}'s title", n + 1),
                *line,
                &en.title,
                &zh.title,
            ));
            if en.code != zh.code {
                problem(format!(
                    "{}: example {}'s code is not its English's",
                    at(*line),
                    n + 1
                ));
            }
        }
        if tr.examples.len() != e.examples.len() {
            let line = lines
                .examples
                .get(e.examples.len())
                .or(lines.examples.last());
            let (n, m) = (tr.examples.len(), e.examples.len());
            problem(format!(
                "{}: {n} examples; its English has {m}",
                at(line.copied().unwrap_or(0))
            ));
        }
    }
    for (field, line, en, zh) in fields.into_iter().filter(|f| !f.3.is_empty()) {
        let (en, zh) = (
            crate::docs::markdown::spans(en),
            crate::docs::markdown::spans(zh),
        );
        for (what, en, zh) in [("the code span", &en.0, &zh.0), ("a link to", &en.1, &zh.1)] {
            let count = |list: &Vec<String>, x: &String| list.iter().filter(|y| *y == x).count();
            let mut seen = BTreeSet::new();
            for x in en.iter().filter(|x| seen.insert(*x)) {
                if count(zh, x) < count(en, x) {
                    let what = what.replace("a link to", "the link to");
                    problem(format!("{}: {field} lacks {what} {x}", at(line)));
                }
            }
            for x in zh.iter().filter(|x| seen.insert(*x)) {
                problem(format!(
                    "{}: {field} has {what} {x}, which its English has not",
                    at(line)
                ));
            }
        }
    }
}

/// Runs an `invoke` example: a JSON list of `{id, args}` calls on a fresh App.
fn run_invoke(make_app: &impl Fn() -> App, code: &str) -> Result<(), String> {
    let calls: Vec<Value> = serde_json::from_str(code).map_err(|e| format!("not JSON: {e}"))?;
    let mut app = make_app();
    for c in calls {
        let id = c["id"].as_str().ok_or("a call without `id`")?;
        let args = c.get("args").cloned().unwrap_or(json!({}));
        app.invoke(id, args)
            .map_err(|e| format!("`{id}` failed: {e}"))?;
    }
    Ok(())
}

/// Runs an `eval` example: its code through `script.eval` on a fresh App.
fn run_eval(make_app: &impl Fn() -> App, code: &str) -> Result<(), String> {
    let mut app = make_app();
    app.invoke("script.eval", json!({ "code": code }))
        .map(drop)
        .map_err(|e| format!("`script.eval` failed: {e}"))
}

/// The embedded doc files must be the files at their paths under the workspace, so a docs root
/// finds them, and every `*.md` file of the docs directory `dir` must be embedded.
#[cfg(not(target_arch = "wasm32"))]
fn files_problems(dir: &str, files: &[crate::DocFile], problem: &mut impl FnMut(String)) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (path, text) in files {
        match std::fs::read_to_string(root.join(path)) {
            Ok(on_disk) if on_disk == *text => {}
            Ok(_) => problem(format!("doc file `{path}` differs from its embedded copy")),
            Err(_) => problem(format!("doc file `{path}` does not exist")),
        }
    }
    let listed = std::fs::read_dir(root.join(dir))
        .into_iter()
        .flatten()
        .flatten();
    let mut names: Vec<String> = listed
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".md"))
        .collect();
    names.sort();
    for path in names.into_iter().map(|n| format!("{dir}/{n}")) {
        if !files.iter().any(|f| f.0 == path) {
            problem(format!(
                "`{path}` is in the docs directory and not embedded"
            ));
        }
    }
}
