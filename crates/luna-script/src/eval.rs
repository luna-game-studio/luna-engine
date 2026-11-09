//! `script.eval`: an agent's TypeScript or JavaScript, run at the invoke boundary in a fresh
//! sandboxed QuickJS-NG context as the body of an async function. It sees `luna.world` (reads,
//! and writes applied at once), every API table through `luna.api`, capabilities through
//! `luna.invoke` and the contract module of every enabled module, within the grants it asked
//! for and the policy allows.

use std::collections::BTreeMap;
use std::sync::Arc;

use luna_abi::status;
use luna_app::{App, Boundary, CapError, Effects, Grants, Limits, ModuleState};
use luna_ecs::{ChannelId, World};
use oxc_allocator::Allocator;
use oxc_ast::ast::Statement;
use oxc_parser::{ParseOptions, Parser};
use oxc_span::SourceType;
use serde_json::Value;

use crate::backend::Backend;
use crate::contract::ContractModule;
use crate::host::Host;
use crate::raw::{Eval, Fail, Scope};
use crate::source::{Program, Source};
use crate::{EVAL_GRANTS, MODULE};

/// The capability's id; an eval never invokes it.
pub(crate) const ID: &str = "script.eval";
/// Checkpoints an eval may spend when it does not say.
const FUEL: u64 = 50_000_000;
const MEMORY_MB: u32 = 64;

fn invalid(why: impl Into<String>) -> CapError {
    CapError::InvalidArgs(why.into())
}

/// Refuses a capability call an eval's own grants do not cover, before it runs with the
/// capability's rights: `script.eval` itself; a mutating or destructive capability whose area
/// the grants do not name (`*` opens only read-only capabilities); and a core World
/// capability that would write a component the eval's `Boundary` refuses or change the script
/// host's singleton.
pub(crate) fn check_invoke(
    app: &App,
    boundary: &Boundary,
    eval: &Eval,
    id: &str,
    args: &Value,
) -> Result<(), Fail> {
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
    if area != "ecs" {
        return Ok(());
    }
    // The core's World capabilities write any data they are given: they get the eval's checks.
    let world = &app.world;
    let host = eval.host.map(|e| e.to_bits());
    let targets = ["entity", "parent"].map(|k| args.get(k).and_then(Value::as_u64));
    if host.is_some() && targets.contains(&host) {
        return denied(format!(
            "invokes `{id}` on the `luna.script` singleton, which holds the eval policy"
        ));
    }
    match id {
        "ecs.spawn" | "ecs.set" => {
            let names = args.get("components").and_then(Value::as_object);
            let mut ids = names.into_iter().flatten();
            let denial = ids.find_map(|(n, _)| {
                let c = world.component_id_by_name(n)?;
                boundary.write_denied(world, c)
            });
            match denial {
                Some(why) => denied(format!("invokes `{id}`, which writes {why}")),
                None => Ok(()),
            }
        }
        "ecs.despawn" | "ecs.attach" | "ecs.detach" => Ok(()),
        _ => denied(format!(
            "script.eval does not invoke `{id}`, which changes World data its grants cannot \
             check"
        )),
    }
}

/// The policy's eval grants: the JSON grants in the `luna.script` singleton's blob
/// [`EVAL_GRANTS`], else writes to every module's inputs, sends to every channel and invokes of
/// every area but `module` (read-only capabilities only, since `*` names no area).
fn policy(world: &World) -> Result<Grants, CapError> {
    let host = world.find_singleton(MODULE).zip(world.blob_id(EVAL_GRANTS));
    let Some(text) = host.and_then(|(e, b)| world.blob(e, b)) else {
        let all = vec!["*".to_string()];
        return Ok(Grants {
            world_write: all.clone(),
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
        world_write: both(&a.world_write, &b.world_write),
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
    expand(&mut grants.world_write, modules);
    let channels = (0..).map_while(|i| app.world.channel_desc(ChannelId(i)));
    expand(&mut grants.send, channels.map(|d| d.record.name.clone()));
    let caps = app.capabilities().iter();
    let areas = caps.map(|(_, d)| d.id.split('.').next().unwrap_or(&d.id).to_string());
    expand(&mut grants.invoke, areas.filter(|a| a != "module"));
    grants
}

/// `code` as the body of the default export, an async function of `luna`. Its import
/// declarations move after the function, where a module may have them; their text is blanked in
/// place, so every other line keeps its number.
fn wrap(path: &str, code: &str) -> String {
    let source_type = if path.ends_with(".ts") {
        SourceType::ts()
    } else {
        SourceType::mjs()
    };
    let allocator = Allocator::default();
    let options = ParseOptions {
        allow_return_outside_function: true,
        ..ParseOptions::default()
    };
    let parsed = Parser::new(&allocator, code, source_type.with_module(true))
        .with_options(options)
        .parse();
    let mut body = code.to_string();
    let mut imports = String::new();
    for s in &parsed.program.body {
        if let Statement::ImportDeclaration(d) = s {
            let range = d.span.start as usize..d.span.end as usize;
            imports += &code[range.clone()];
            imports.push('\n');
            let blank = code[range.clone()]
                .bytes()
                .map(|b| if b == b'\n' { '\n' } else { ' ' });
            body.replace_range(range, &blank.collect::<String>());
        }
    }
    format!("export default async function (luna) {{{body}\n}}\n{imports}")
}

/// The contract module of `name`, which must be enabled.
fn contract(app: &App, name: &str) -> Result<String, String> {
    let enabled = matches!(
        app.module_state(name),
        Some(ModuleState::Enabled | ModuleState::Core)
    );
    let exports = app.exports(name).filter(|_| enabled);
    let exports = exports.ok_or_else(|| {
        format!(
            "script.eval imports `luna` and the contract modules of enabled modules; `{name}` \
             is not an enabled module"
        )
    })?;
    Ok(ContractModule::new(&app.world, &exports).js())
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
    let mut cmds = app.world.commands();
    let app: *mut App = app;
    let mut scope = Scope::Invoke {
        // SAFETY: `app` is the caller's exclusive App; the scope's pointers are its only users
        // until the call returns.
        world: unsafe { &mut (*app).world },
        app,
        boundary,
        cmds: &mut cmds,
        eval: Some(eval),
    };
    let r = host.eval(&mut scope, entry, test);
    drop(scope);
    // SAFETY: the scope is done with the App.
    let app = unsafe { &mut *app };
    cmds.apply(&mut app.world);
    r
}

/// Runs test `test` of script module test file `file` of `source` against `app`, as eval code
/// with every grant, on QuickJS-NG without limits, with `luna.math` for `Math` when `platform`.
/// The test gets `t`: `luna.world`, `api`, `invoke`, `update(n)`, `fixed(n)` and asserts. With
/// `test` "" it returns the JSON list of the file's tests.
pub(crate) fn test(
    app: &mut App,
    source: &Source,
    file: &str,
    test: &str,
    platform: bool,
) -> Result<String, String> {
    let all = vec!["*".to_string()];
    let everything = Grants {
        world_write: all.clone(),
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
    let mut program = Program::build(source, file, |name| contract(app, name))?;
    program.platform = platform;
    let program = Arc::new(program);
    let host = Host::new(ID, program, Backend::QuickJs, None, named.clone())?;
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

/// Runs `script.eval { code, lang?, fuel?, memory_mb?, grants? }`; returns `{ value, logs }`.
pub(crate) fn run(app: &mut App, args: Value) -> Result<Value, CapError> {
    if crate::settings(&app.world).eval != 1 {
        return Err(CapError::Denied(
            "script.eval is off: set `eval` of `luna-script::ScriptSettings` on the \
             `luna.script` singleton to 1 to let agents run code"
                .into(),
        ));
    }
    let code = args["code"]
        .as_str()
        .ok_or_else(|| invalid("`code` must be a string"))?;
    let lang = match args.get("lang").map(Value::as_str) {
        None | Some(Some("ts")) => "ts",
        Some(Some("js")) => "js",
        _ => return Err(invalid("`lang` is \"ts\" or \"js\"")),
    };
    let number = |key: &str, default: u64| match args.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| invalid(format!("`{key}` must be a positive integer"))),
    };
    let limits = Limits {
        fuel_per_frame: number("fuel", FUEL)?,
        memory_mb: number("memory_mb", MEMORY_MB.into())?.min(u32::MAX.into()) as u32,
    };
    let policy = policy(&app.world)?;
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

    let entry = format!("eval.{lang}");
    let files = BTreeMap::from([(entry.clone(), wrap(&entry, code))]);
    let source = Source::Files(Arc::new(files));
    let program = Program::build(&source, &entry, |name| contract(app, name)).map_err(invalid)?;
    // The sandbox, whatever backend trusted modules run on.
    let host = Host::new(
        ID,
        Arc::new(program),
        Backend::QuickJs,
        Some(&limits),
        grants.invoke,
    )
    .map_err(CapError::Failed)?;

    let eval = Eval {
        apis: Vec::new(),
        host: app.world.find_singleton(MODULE),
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
