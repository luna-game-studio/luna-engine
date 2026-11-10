//! The docs check.

use std::collections::BTreeSet;

use luna_ecs::{FieldHint, Registry};
use serde_json::{Value, json};

use crate::{App, CORE, DocEntry, reflect};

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
pub fn check_docs(make_app: impl Fn() -> App, module: &str) -> Result<(), Vec<String>> {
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
    if rec.manifest.build == crate::Build::Static && rec.manifest.docs.is_some() {
        files_problems(&rec.module.docs(), &mut problem);
    }
    let errors = app.docs.errors(module);
    errors.into_iter().for_each(&mut problem);
    let entries: Vec<DocEntry> = app
        .docs
        .modules()
        .find(|(m, _)| *m == module)
        .map(|(_, e)| e.to_vec())
        .unwrap_or_default();
    let loaded: BTreeSet<String> = app
        .docs
        .modules()
        .flat_map(|(_, e)| e.iter().map(|e| e.id.clone()))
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
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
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
/// finds them.
#[cfg(not(target_arch = "wasm32"))]
fn files_problems(files: &[crate::DocFile], problem: &mut impl FnMut(String)) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (path, text) in files {
        match std::fs::read_to_string(root.join(path)) {
            Ok(on_disk) if on_disk == *text => {}
            Ok(_) => problem(format!("doc file `{path}` differs from its embedded copy")),
            Err(_) => problem(format!("doc file `{path}` does not exist")),
        }
    }
}
