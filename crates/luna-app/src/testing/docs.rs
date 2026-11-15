//! The docs check.

use std::collections::BTreeSet;

use luna_ecs::Registry;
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

/// What `module` declares that needs its doc file, as `(kind, id)`: its components, channels
/// and API entries, and for the core every host and C function of `abi.json`.
fn registered(app: &App, module: &str) -> Vec<(&'static str, String)> {
    let rec = app
        .modules
        .iter()
        .find(|r| r.manifest.name == module)
        .unwrap();
    let mut out: Vec<(&'static str, String)> = Vec::new();
    let (mut components, mut channels) = (rec.owned.components.clone(), rec.owned.channels.clone());
    if module == CORE {
        // What every Registry registers before any module loads belongs to the core.
        let w = Registry::new();
        components.extend(w.components().map(|(_, d)| d.name.clone()));
        let ids = (0..).map_while(|i| w.channel_desc(luna_ecs::ChannelId(i)));
        channels.extend(ids.map(|d| d.record.name.clone()));
        #[cfg(not(target_arch = "wasm32"))]
        out.extend(abi_functions());
    }
    out.extend(components.into_iter().map(|c| ("component", c)));
    out.extend(channels.into_iter().map(|c| ("channel", c)));
    out.extend(app.apis.entry_ids(module).into_iter().map(|e| ("api", e)));
    out
}

/// Every function of `abi.json`, as `(kind, name)`.
#[cfg(not(target_arch = "wasm32"))]
fn abi_functions() -> Vec<(&'static str, String)> {
    let abi: Value = serde_json::from_str(luna_abi::ABI_JSON).expect("abi.json is JSON");
    let functions = abi["functions"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for f in functions {
        let name = f["name"].as_str().unwrap_or_default().to_string();
        for s in f["surfaces"].as_array().into_iter().flatten() {
            let kind = match s.as_str() {
                Some("host") => "host_function",
                _ => "c_function",
            };
            out.push((kind, name.clone()));
        }
    }
    out
}

/// The params or fields a missing doc file may describe: a component's or channel's fields, an
/// API entry's input record's fields, a host or C function's params.
fn describable(app: &App, module: &str, kind: &str, id: &str) -> Vec<String> {
    let names = |v: &Value, key: &str| -> Vec<String> {
        let list = v[key].as_array().into_iter().flatten();
        list.filter_map(|f| f["name"].as_str().map(str::to_string))
            .collect()
    };
    match kind {
        "api" => {
            let (table, entry) = id.rsplit_once('.').unwrap_or_default();
            let tables = app.apis.descriptions(module);
            let desc = tables.iter().find(|d| d["api"]["name"] == table);
            let functions = desc.and_then(|d| d["functions"].as_array());
            let f = functions.and_then(|f| f.iter().find(|f| f["name"] == entry));
            f.map_or_else(Vec::new, |f| names(&f["input"], "fields"))
        }
        #[cfg(not(target_arch = "wasm32"))]
        "host_function" | "c_function" => {
            let abi: Value = serde_json::from_str(luna_abi::ABI_JSON).expect("abi.json is JSON");
            let functions = abi["functions"].as_array().cloned().unwrap_or_default();
            let f = functions.iter().find(|f| f["name"] == id);
            f.map_or_else(Vec::new, |f| names(f, "params"))
        }
        _ => names(&descriptor(app, kind, id), "fields"),
    }
}

/// A component's or channel's descriptor as JSON.
fn descriptor(app: &App, kind: &str, id: &str) -> Value {
    let w = &app.registry;
    match kind {
        "component" => w
            .component_id_by_name(id)
            .and_then(|c| w.component_desc(c))
            .map(reflect::describe),
        "channel" => w
            .channel_id(id)
            .and_then(|c| w.channel_desc(c))
            .map(|d| reflect::describe(&d.record)),
        _ => None,
    }
    .unwrap_or(Value::Null)
}

/// Checks `module`'s structured docs against the App from `make_app`, which must contain it:
/// every doc file parses; every component, channel and API table entry the module declares (and
/// for the core every host and C function of `abi.json`) has its file
/// (`docs/component/<Name>.md`, `docs/api/<table>/<entry>.md`, `docs/c_function/<name>.md`),
/// and every file names one; a file's items name its declaration's fields, params or statuses,
/// each once; every capability has a summary in its descriptor; `see_also` and `refs` name
/// loaded entries; `errors` use status names of the status table; operations have a goal and
/// steps; keywords are English; `invoke` examples of the entries read from files run on a fresh
/// App from `make_app`, and so do `eval` examples, through `script.eval`, when that App has it
/// (with eval on); every translation table of its docs keeps a table's rules. For a static
/// module, the `*.md` files of its docs directory and of its kind directories and its
/// translation tables are exactly the files it embeds, and the directory holds no `*.luna` file.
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
    let (entries, errors, entry_files, unjoined) = docs.map_or_else(Default::default, |d| {
        (
            d.entries.clone(),
            d.errors.clone(),
            d.files.clone(),
            d.unjoined.clone(),
        )
    });
    let home = docs.and_then(|d| d.home.clone());
    errors.into_iter().for_each(&mut problem);
    #[cfg(not(target_arch = "wasm32"))]
    let report = docs.map_or_else(Vec::new, |d| translations(module, d));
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

    // Where a missing component's or channel's file goes: the docs directory of its crate, else
    // the module's.
    let mut dirs: Vec<&str> = match rec.manifest.build {
        crate::Build::Static => files.iter().map(|f| crate::docs::docs_dir(f)).collect(),
        _ => Vec::new(),
    };
    dirs.extend(rec.manifest.docs.as_deref());
    // An API entry's file goes in the module's docs directory, a host or C function's in
    // luna-abi's, a component's or channel's in the docs directory of its crate, else the
    // module's.
    let dir_of = |kind: &str, id: &str| {
        let krate = match kind {
            "api" => "",
            "host_function" | "c_function" => "luna-abi",
            _ => id.split_once("::").map_or("", |(c, _)| c),
        };
        let own = dirs.iter().find(|d| d.split('/').any(|part| part == krate));
        let module_dir = home.as_deref().or(dirs.last().copied());
        own.copied()
            .or(module_dir)
            .map_or("docs".to_string(), str::to_string)
    };
    for (kind, id) in &needed {
        if entries.iter().any(|e| e.id == *id && e.kind == *kind) {
            continue;
        }
        let name = match *kind {
            "api" => id
                .rsplit_once('.')
                .map_or(id.clone(), |(t, e)| format!("{t}/{e}")),
            _ => id
                .rsplit_once("::")
                .map_or(id.as_str(), |(_, n)| n)
                .to_string(),
        };
        // A file that holds it, or that did not parse at its path, fails on its own.
        let path = std::path::Path::new(kind).join(format!("{name}.md"));
        let at = |p: &str| std::path::Path::new(p).ends_with(&path);
        let filed = |(i, p): &(String, String)| i == id || (i.is_empty() && at(p));
        if entry_files.iter().any(filed) {
            continue;
        }
        let (what, its) = match *kind {
            "api" => ("api entry", "params"),
            "host_function" | "c_function" => (*kind, "params"),
            _ => (*kind, "fields"),
        };
        problem(format!(
            "{what} `{id}` has no doc: write {}/{kind}/{name}.md; its {its}: {}",
            dir_of(kind, id),
            describable(&app, module, kind, id).join(", ")
        ));
    }
    for (kind, id, path) in &unjoined {
        let of_kind = needed.iter().filter(|(k, _)| k == kind);
        let near = of_kind.min_by_key(|(_, n)| crate::capability::edit_distance(id, n));
        let near = near.map_or(String::new(), |(_, n)| format!("; nearest: {n}"));
        let (what, is) = match kind.as_str() {
            "api" => ("api entry", "provided"),
            "host_function" | "c_function" => (kind.as_str(), "in abi.json"),
            _ => (kind.as_str(), "registered"),
        };
        problem(format!("doc file {path}: no {what} `{id}` is {is}{near}"));
    }
    for d in app.capabilities.of_module(module) {
        if d.summary.trim().is_empty() {
            problem(format!("capability `{}` has no summary", d.id));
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
        let checked = ["component", "channel", "api"];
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
        if e.kind == "operation" && (e.goal.is_empty() || e.steps.is_empty()) {
            bad("an operation needs a goal and steps".into());
        }
        // Its Chinese keywords go in the table of the directory its file is in, or for a
        // capability (whose keywords its descriptor holds) the module's manifest names.
        let generated = matches!(e.kind.as_str(), "capability" | "singleton");
        let file = entry_files.iter().find(|f| f.0 == e.id);
        let dir = match generated {
            true => home.clone(),
            false => file.map(|f| crate::docs::docs_dir(&f.1).to_string()),
        };
        for k in e.keywords.iter().filter(|k| k.chars().any(is_cjk)) {
            let to = dir
                .as_ref()
                .map_or("a translation".into(), |d| format!("{d}/zh-CN.docs.toml"));
            bad(format!("keyword `{k}` is not English; move it to {to}"));
        }
        // A capability's examples run under `check_capabilities`.
        for (n, ex) in e.examples.iter().enumerate().filter(|_| !generated) {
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

/// Reports, for `zh-CN` and every other language the module ships, its entries read from files
/// and, when its manifest names a docs directory, its capabilities and singletons, whose
/// translation is missing, stale or partial, in id order. The store left out every translation
/// that breaks a rule of its table, with its error.
#[cfg(not(target_arch = "wasm32"))]
fn translations(module: &str, docs: &crate::docs::Parsed) -> Vec<TranslationState> {
    let generated = |e: &DocEntry| matches!(e.kind.as_str(), "capability" | "singleton");
    let mut operations: Vec<&DocEntry> = (docs.entries.iter())
        .filter(|e| match generated(e) {
            true => docs.home.is_some(),
            false => docs.files.iter().any(|f| f.0 == e.id),
        })
        .collect();
    operations.sort_by(|a, b| a.id.cmp(&b.id));
    let mut langs = BTreeSet::from(["zh-CN"]);
    langs.extend(docs.translations.iter().map(|t| t.lang.as_str()));
    let mut report = Vec::new();
    for lang in langs {
        for e in &operations {
            let source = crate::docs::source_of(e);
            let state = match docs.translation(&e.id, lang) {
                None => Some("missing"),
                Some(t) if t.source != source => Some("stale"),
                Some(t) => partial(e, &t.entry).then_some("partial"),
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

/// Every entry of `module` a translation table can translate, in id order, as `(dir, id,
/// english)`: the docs directory whose `<lang>.docs.toml` holds its translations, and its
/// English under a table's keys with the `source` a translation made from it now writes.
#[cfg(not(target_arch = "wasm32"))]
pub fn translatable(app: &mut App, module: &str) -> Vec<(String, String, Value)> {
    let Some(docs) = app.docs.module(module) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String, Value)> = (docs.entries.iter())
        .filter_map(|e| {
            let dir = match e.kind.as_str() {
                "capability" | "singleton" => docs.home.clone()?,
                _ => {
                    let file = docs.files.iter().find(|f| f.0 == e.id)?;
                    crate::docs::docs_dir(&file.1).to_string()
                }
            };
            let mut english = crate::docs::english_view(e);
            english["source"] = json!(crate::docs::source_of(e));
            Some((dir, e.id.clone(), english))
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Whether fresh translation `t` of `e` leaves out a field whose English has text.
#[cfg(not(target_arch = "wasm32"))]
fn partial(e: &DocEntry, t: &DocEntry) -> bool {
    let titles = (e.examples.iter().enumerate())
        .any(|(n, x)| !x.title.is_empty() && t.examples.get(n).is_none_or(|y| y.title.is_empty()));
    let lacks = |en: &[crate::DocField], tr: &[crate::DocField]| {
        (en.iter()).any(|f| !f.summary.is_empty() && !tr.iter().any(|t| t.name == f.name))
    };
    let errors = (e.errors.iter())
        .any(|x| !x.when.is_empty() && !t.errors.iter().any(|t| t.status == x.status));
    let returns = crate::docs::returns_prose(&e.returns) && t.returns.is_empty();
    (t.goal.is_empty() && !e.goal.is_empty())
        || (t.steps.is_empty() && !e.steps.is_empty())
        || (t.details.is_empty() && !e.details.is_empty())
        || (t.title.is_empty() && !e.title.is_empty())
        || (t.deprecated.is_none() && e.deprecated.is_some())
        || titles
        || lacks(&e.fields, &t.fields)
        || lacks(&e.params, &t.params)
        || errors
        || returns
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
/// finds them, and every `*.md` file of each docs directory they are in (and of `dir`) and of
/// its kind directories, and every translation table there, must be embedded. A `*.luna` file
/// there, or an API entry's file outside a table's directory, is refused.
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
    // The core embeds three crates' directories.
    let mut dirs: Vec<&str> = files.iter().map(|f| crate::docs::docs_dir(f.0)).collect();
    dirs.push(dir);
    dirs.sort();
    dirs.dedup();
    for dir in dirs {
        dir_problems(&root, dir, files, problem);
    }
}

/// [`files_problems`] for one docs directory `dir`.
#[cfg(not(target_arch = "wasm32"))]
fn dir_problems(
    root: &std::path::Path,
    dir: &str,
    files: &[crate::DocFile],
    problem: &mut impl FnMut(String),
) {
    let listed = |sub: &str| {
        let read = std::fs::read_dir(root.join(dir).join(sub));
        let names = read.into_iter().flatten().flatten();
        let names = names.map(|e| e.file_name().to_string_lossy().into_owned());
        names.map(|n| format!("{sub}{n}")).collect::<Vec<_>>()
    };
    let mut subs = vec![String::new()];
    for kind in luna_abi::docs::FILE_KINDS {
        subs.push(format!("{kind}/"));
    }
    let tables = listed("api/").into_iter();
    subs.extend(
        tables
            .filter(|t| root.join(dir).join(t).is_dir())
            .map(|t| t + "/"),
    );
    let mut lunas: Vec<String> = subs.iter().flat_map(|s| listed(s)).collect();
    lunas.retain(|n| n.ends_with(".luna"));
    lunas.sort();
    for luna in lunas {
        problem(format!(
            "doc file {dir}/{luna}: a docs directory holds Markdown files and `<lang>.docs.toml` \
             tables, not this file"
        ));
    }
    for stray in listed("api/").iter().filter(|n| n.ends_with(".md")) {
        let name = stray.trim_start_matches("api/");
        problem(format!(
            "doc file {dir}/{stray}: an API entry's file is in its table's directory, \
             api/<table>/{name}"
        ));
    }
    let mut names: Vec<String> = listed("")
        .into_iter()
        .filter(|n| n.ends_with(".md") || n.ends_with(".docs.toml"))
        .collect();
    names.extend(luna_abi::docs::kind_files(&root.join(dir)));
    names.sort();
    for path in names.into_iter().map(|n| format!("{dir}/{n}")) {
        if !files.iter().any(|f| f.0 == path) {
            problem(format!(
                "`{path}` is in the docs directory and not embedded"
            ));
        }
    }
}
