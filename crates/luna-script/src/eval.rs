//! `script.eval`: an agent's JavaScript, run at the invoke boundary in a fresh
//! sandboxed script context as the body of a function. It sees `luna.registry` (reads,
//! and writes applied at once), every API table through `luna.api`, capabilities through
//! `luna.invoke` and the contract module of every enabled module, within the grants it asked
//! for and the policy allows.

use std::collections::BTreeMap;
use std::sync::Arc;

use luna_abi::status;
use luna_app::{App, Boundary, CapError, Effects, Grants, Limits};
use luna_ecs::{ChannelId, Registry};
use luna_js_syntax::ast::Statement;
use luna_js_syntax::{Arena, Goal};
use serde_json::Value;

use crate::contract::ContractModule;
use crate::host::Host;
use crate::raw::{Eval, Fail, Scope};
use crate::source::{Program, Source};
use crate::{EVAL_GRANTS, MODULE};

/// The capability's id; an eval never invokes it.
pub(crate) const ID: &str = "script.eval";
const TIMEOUT_MS: u64 = 60_000;
const MEMORY_MB: u32 = 64;

fn invalid(why: impl Into<String>) -> CapError {
    CapError::InvalidArgs(why.into())
}

/// Refuses a capability call an eval's own grants do not cover, before it runs with the
/// capability's rights: `script.eval` itself; a mutating or destructive capability whose area
/// the grants do not name (`*` opens only read-only capabilities); and a changing core Registry
/// capability (`ecs.snapshot.restore`), which replaces data the eval's grants cannot check.
pub(crate) fn check_invoke(app: &App, eval: &Eval, id: &str) -> Result<(), Fail> {
    let denied = |why: String| Err((status::DENIED, why));
    // An unknown id fails in `App::invoke` with the closest ids.
    let Some(desc) = app.capabilities().get(id) else {
        return Ok(());
    };
    let id = desc.id.as_str();
    if id == ID {
        return denied(format!("script.eval does not invoke `{id}`"));
    }
    if desc.effects == Effects::ReadOnly {
        return Ok(());
    }
    let area = id.split('.').next().unwrap_or(id);
    if !eval.named.iter().any(|a| a == area) {
        return denied(format!(
            "invokes `{id}`, which is {}; script.eval invokes a capability that changes the \
             engine only when its grants name the area in `invoke` (`\"invoke\": [\"{area}\"]`), \
             while `*` opens read-only capabilities only",
            desc.effects.as_str()
        ));
    }
    if area == "ecs" {
        return denied(format!(
            "script.eval does not invoke `{id}`, which changes Registry data its grants cannot \
             check"
        ));
    }
    Ok(())
}

/// The policy's eval grants: the JSON grants in the `luna.script` singleton's blob
/// [`EVAL_GRANTS`], else writes to every module's inputs, sends to every channel and invokes of
/// every area but `module` (read-only capabilities only, since `*` names no area).
fn policy(registry: &Registry) -> Result<Grants, CapError> {
    let host = registry
        .find_singleton(MODULE)
        .zip(registry.blob_id(EVAL_GRANTS));
    let Some(text) = host.and_then(|(e, b)| registry.blob(e, b)) else {
        let all = vec!["*".to_string()];
        return Ok(Grants {
            registry_write: all.clone(),
            send: all.clone(),
            invoke: all,
            ..Grants::default()
        });
    };
    serde_json::from_slice(text)
        .map_err(|e| CapError::Failed(format!("the eval policy in `{EVAL_GRANTS}`: {e}")))
}

/// What both lists allow; `*` allows every name.
fn both(a: &[String], b: &[String]) -> Vec<String> {
    let all = |l: &[String]| l.iter().any(|n| n == "*");
    match (all(a), all(b)) {
        (true, _) => b.to_vec(),
        (_, true) => a.to_vec(),
        _ => a.iter().filter(|n| b.contains(n)).cloned().collect(),
    }
}

fn intersect(a: &Grants, b: &Grants) -> Grants {
    Grants {
        registry_write: both(&a.registry_write, &b.registry_write),
        send: both(&a.send, &b.send),
        invoke: both(&a.invoke, &b.invoke),
        gpu: a.gpu && b.gpu,
        modules: a.modules && b.modules,
        io_read: a.io_read && b.io_read,
        io_write: a.io_write && b.io_write,
    }
}

/// `list` with `*` replaced by every name of `all`.
fn expand(list: &mut Vec<String>, all: impl Iterator<Item = String>) {
    if let Some(i) = list.iter().position(|n| n == "*") {
        list.remove(i);
        list.extend(all);
        list.sort();
        list.dedup();
    }
}

/// `grants` with each `*` replaced by every module, channel or capability area of `app`; the
/// area `module` is invoked only when named.
fn concrete(app: &App, mut grants: Grants) -> Grants {
    let modules = app.modules().into_iter().map(|m| m.manifest.name);
    expand(&mut grants.registry_write, modules);
    let channels = (0..).map_while(|i| app.registry.channel_desc(ChannelId(i)));
    expand(&mut grants.send, channels.map(|d| d.record.name.clone()));
    let caps = app.capabilities().iter();
    let areas = caps.map(|(_, d)| d.id.split('.').next().unwrap_or(&d.id).to_string());
    expand(&mut grants.invoke, areas.filter(|a| a != "module"));
    grants
}

/// `code` as the body of the default export, a function of `luna`, with the map of
/// its positions back to `code`. Its import declarations move after the function, where a
/// module may have them, and their text is blanked in place, to a `;`. Code that does not parse is an
/// error with its position in `code`; so is code whose parse takes more than `room` bytes.
fn wrap(path: &str, code: &str, room: usize) -> Result<crate::edit::Edited, String> {
    let source = crate::transform::source(path, code)?;
    let arena = Arena::new();
    let goal = Goal::ModuleWithReturn;
    let mut room = crate::transform::Room { left: room };
    let parsed = crate::transform::parse(&arena, &source, path, goal, &mut room)?;
    if parsed.program.hashbang.is_some() {
        return Err(format!(
            "SyntaxError: a hashbang (`#!`) is not allowed in eval code\n    at {path}:1:1"
        ));
    }
    let mut edits = crate::edit::Edits::default();
    let function = if cfg!(target_arch = "wasm32") {
        "export default function (luna) {"
    } else {
        "export default async function (luna) {"
    };
    edits.insert(0, function);
    let mut imports = String::new();
    for s in &parsed.program.body {
        if let Statement::ImportDeclaration(d) = s {
            let text = &code[d.span.start as usize..d.span.end as usize];
            imports += text;
            imports.push('\n');
            // Blanked to a `;`, so the statements around it end where they did.
            let blank = text.chars().enumerate();
            let blank = blank.map(|(i, c)| match (i, c) {
                (0, _) => ';',
                (_, '\n') => c,
                _ => ' ',
            });
            edits.replace(d.span.start, d.span.end, blank.collect::<String>());
        }
    }
    edits.insert(code.len() as u32, format!("\n}}\n{imports}"));
    Ok(edits.apply(code))
}

/// The contract module of `name`, enabled or not: a disabled or faulted module's data stays in
/// the Registry, and an agent may repair it before enabling the module again.
fn contract(app: &App, name: &str) -> Result<String, String> {
    let exports = app.exports(name).ok_or_else(|| {
        format!(
            "script.eval imports `luna` and the contract modules of the App's modules; `{name}` \
             is not a module of this App"
        )
    })?;
    Ok(ContractModule::new(&app.registry, &exports).js())
}

/// Runs `host`'s module `entry` as eval code at `app`'s invoke boundary (or its test `test`);
/// its commands apply as it makes them.
fn call(
    app: &mut App,
    host: &Host,
    boundary: &Boundary,
    eval: Eval,
    entry: &str,
    test: Option<&str>,
) -> Result<Option<String>, Fail> {
    let mut cmds = app.registry.commands();
    let app: *mut App = app;
    let mut scope = Scope::Invoke {
        // SAFETY: `app` is the caller's exclusive App; the scope's pointers are its only users
        // until the call returns.
        registry: unsafe { &mut (*app).registry },
        app,
        boundary,
        cmds: &mut cmds,
        eval: Some(eval),
    };
    let r = host.eval(&mut scope, entry, test);
    drop(scope);
    // SAFETY: the scope is done with the App.
    let app = unsafe { &mut *app };
    cmds.apply(&mut app.registry);
    r
}

/// Runs test `test` of script module test file `file` of `source` against `app`, as eval code
/// with every grant, with `luna.math` for `Math` when `platform`
/// or the module ships `compiled`.
/// The test gets `t`: `luna.registry`, `api`, `invoke`, `update(n)`, `fixed(n)` and asserts. With
/// `test` "" it returns the JSON list of the file's tests.
pub(crate) fn test(
    app: &mut App,
    source: &Source,
    file: &str,
    test: &str,
    platform: bool,
    compiled: bool,
) -> Result<String, String> {
    let all = vec!["*".to_string()];
    let everything = Grants {
        registry_write: all.clone(),
        send: all.clone(),
        invoke: all,
        ..Grants::default()
    };
    let grants = concrete(app, everything);
    let areas = app.capabilities().iter();
    let mut named: Vec<String> = areas
        .map(|(_, d)| d.id.split('.').next().unwrap_or(&d.id).to_string())
        .collect();
    named.sort();
    named.dedup();
    let boundary = app.boundary(&grants);
    let build = Program::build(source, file, platform, compiled, None, |name| {
        contract(app, name)
    });
    let program = build?;
    let program = Arc::new(program);
    let backend = crate::backend::choose(false).map_err(|e| e.to_string())?;
    let host = Host::new(ID, program, backend, None, named.clone(), true)?;
    let eval = Eval {
        apis: Vec::new(),
        host: None,
        named,
        test: true,
    };
    match call(app, &host, &boundary, eval, file, Some(test)) {
        Ok(text) => Ok(text.unwrap_or_else(|| "null".into())),
        Err((_, why)) => Err(why),
    }
}

/// Runs `script.eval { code, timeout_ms?, memory_mb?, grants? }`; returns `{ value, logs }`.
pub(crate) fn run(app: &mut App, args: Value) -> Result<Value, CapError> {
    if crate::settings(&app.registry).eval != 1 {
        return Err(CapError::Denied(
            "script.eval is off: set `eval` of `luna-script::ScriptSettings` on the \
             `luna.script` singleton to 1 to let agents run code"
                .into(),
        ));
    }
    let code = args["code"]
        .as_str()
        .ok_or_else(|| invalid("`code` must be a string"))?;
    if cfg!(target_arch = "wasm32") && args.get("timeout_ms").is_some() {
        return Err(invalid("`timeout_ms` is available only for native eval"));
    }
    let number = |key: &str, default: u64| match args.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| invalid(format!("`{key}` must be a positive integer"))),
    };
    let limits = Limits {
        memory_mb: number("memory_mb", MEMORY_MB.into())?.min(u32::MAX.into()) as u32,
        timeout_ms: number("timeout_ms", TIMEOUT_MS)?,
    };
    let policy = policy(&app.registry)?;
    let grants = match args.get("grants") {
        None => policy,
        Some(g) => {
            let asked: Grants =
                serde_json::from_value(g.clone()).map_err(|e| invalid(format!("`grants`: {e}")))?;
            intersect(&policy, &asked)
        }
    };
    let named = grants
        .invoke
        .iter()
        .filter(|a| *a != "*")
        .cloned()
        .collect();
    let grants = concrete(app, grants);
    let boundary = app.boundary(&grants);

    let entry = "eval.js".to_string();
    let room = crate::source::room(limits.memory_mb);
    // Code that takes more memory to read than the eval has is a limit it hit.
    let refused = |why: String| match why.contains(crate::transform::PAST_CAP) {
        true => CapError::Limit(why),
        false => invalid(why),
    };
    let wrapped = wrap(&entry, code, room).map_err(refused)?;
    let files = BTreeMap::from([(entry.clone(), wrapped.code)]);
    let source = Source::Files(Arc::new(files));
    let build = Program::build(&source, &entry, false, false, Some(room), |name| {
        contract(app, name)
    });
    let mut program = build.map_err(refused)?;
    program.wrapped(&entry, wrapped.map);
    let backend = crate::backend::choose(false).map_err(|e| CapError::Failed(e.to_string()))?;
    let host = Host::new(
        ID,
        Arc::new(program),
        backend,
        Some(&limits),
        grants.invoke,
        true,
    )
    .map_err(CapError::Failed)?;

    let eval = Eval {
        apis: Vec::new(),
        host: app.registry.find_singleton(MODULE),
        named,
        test: false,
    };
    match call(app, &host, &boundary, eval, &entry, None) {
        Ok(Some(text)) => serde_json::from_str(&text)
            .map_err(|e| CapError::Failed(format!("the eval's result is not JSON: {e}"))),
        Ok(None) => Err(CapError::Failed("the eval returned no result".into())),
        Err((code, why)) => Err(CapError::from_status(code, why)),
    }
}
