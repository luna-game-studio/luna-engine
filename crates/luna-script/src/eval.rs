//! `script.eval` runs a debugger's JavaScript between frames, with immediate Registry writes,
//! API tables, capabilities and contract modules.

use std::collections::BTreeMap;
use std::sync::Arc;

use luna_app::{App, CapError, Limits};
use luna_js_syntax::ast::{ExportDefaultDeclarationKind, Expression, Statement};
use luna_js_syntax::{Arena, Goal};
use serde_json::Value;

use crate::contract::ContractModule;
use crate::host::Host;
use crate::raw::{Eval, Fail, Scope};
use crate::source::{Program, Source};

/// The capability's id; an eval never invokes it.
pub(crate) const ID: &str = "script.eval";
const TIMEOUT_MS: u64 = 60_000;
const MEMORY_MB: u32 = 64;

fn invalid(why: impl Into<String>) -> CapError {
    CapError::InvalidArgs(why.into())
}

fn is_function(expr: &Expression<'_>) -> bool {
    match expr {
        Expression::ArrowFunctionExpression(_) => true,
        Expression::FunctionExpression(f) => !f.generator,
        Expression::ParenthesizedExpression(e) => is_function(&e.expression),
        _ => false,
    }
}

/// Exports a serialized function or wraps a function body. Imports move outside the wrapper.
/// The edit map gives errors their positions in the original code.
fn wrap(path: &str, code: &str, room: usize) -> Result<crate::edit::Edited, String> {
    let source = crate::transform::source(path, code)?;
    let arena = Arena::new();
    let goal = Goal::ModuleWithReturn;
    let mut room = crate::transform::Room { left: room };
    let mut edits = crate::edit::Edits::default();
    let parsed = match crate::transform::parse(&arena, &source, path, goal, &mut room) {
        Err(why)
            if why.starts_with("SyntaxError:")
                && (code.trim_start().starts_with("function")
                    || code.trim_start().starts_with("async")) =>
        {
            // An anonymous function is a syntax error until it has `export default`.
            edits.insert(0, "export default ");
            let wrapped = edits.apply(code);
            let function = {
                let source = crate::transform::source(path, &wrapped.code)?;
                let arena = Arena::new();
                let parsed =
                    crate::transform::parse(&arena, &source, path, Goal::Module, &mut room);
                match parsed {
                    Ok(p) => matches!(p.program.body.as_slice(),
                        [Statement::ExportDefaultDeclaration(d)]
                            if matches!(&d.declaration, ExportDefaultDeclarationKind::FunctionDeclaration(f) if !f.generator)),
                    Err(limit) if limit.contains(crate::transform::PAST_CAP) => return Err(limit),
                    Err(_) => false,
                }
            };
            return if function { Ok(wrapped) } else { Err(why) };
        }
        parsed => parsed?,
    };
    if parsed.program.hashbang.is_some() {
        return Err(format!(
            "SyntaxError: a hashbang (`#!`) is not allowed in eval code\n    at {path}:1:1"
        ));
    }
    if parsed.program.directives.is_empty() {
        let serialized = match parsed.program.body.as_slice() {
            [Statement::ExpressionStatement(s)] if is_function(&s.expression) => Some(s.span.start),
            [Statement::FunctionDeclaration(f)] if !f.generator => Some(f.span.start),
            _ => None,
        };
        if let Some(at) = serialized {
            edits.insert(at, "export default ");
            return Ok(edits.apply(code));
        }
    }
    let function = if cfg!(target_arch = "wasm32") {
        "export default function (luna, args) {{"
    } else {
        "export default async function (luna, args) {{"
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
    edits.insert(code.len() as u32, format!("\n}}}}\n{imports}"));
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
    entry: &str,
    test: Option<&str>,
    args: &str,
) -> Result<Option<String>, Fail> {
    let mut cmds = app.registry.commands();
    let app: *mut App = app;
    let mut scope = Scope::Invoke {
        // SAFETY: `app` is the caller's exclusive App; the scope's pointers are its only users
        // until the call returns.
        registry: unsafe { &mut (*app).registry },
        app,
        boundary: None,
        cmds: &mut cmds,
        eval: Some(Eval {
            apis: Vec::new(),
            test: test.is_some(),
        }),
    };
    let r = host.eval(&mut scope, entry, test, args);
    drop(scope);
    // SAFETY: the scope is done with the App.
    let app = unsafe { &mut *app };
    cmds.apply(&mut app.registry);
    r
}

/// Runs test `test` of script module test file `file` of `source` against `app`, as eval code
/// with `luna.math` for `Math` when `platform` or the module ships `compiled`.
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
    let build = Program::build(source, file, platform, compiled, None, |name| {
        contract(app, name)
    });
    let program = build?;
    let program = Arc::new(program);
    let backend = crate::backend::choose(false).map_err(|e| e.to_string())?;
    let host = Host::new(ID, program, backend, None, None, true)?;
    match call(app, &host, file, Some(test), "null") {
        Ok(text) => Ok(text.unwrap_or_else(|| "null".into())),
        Err((_, why)) => Err(why),
    }
}

/// Runs `script.eval { code, args?, timeout_ms?, memory_mb? }` and returns `{ value, logs }`.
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
    let host = Host::new(ID, Arc::new(program), backend, Some(&limits), None, true)
        .map_err(CapError::Failed)?;

    match call(app, &host, &entry, None, &args["args"].to_string()) {
        Ok(Some(text)) => serde_json::from_str(&text)
            .map_err(|e| CapError::Failed(format!("the eval's result is not JSON: {e}"))),
        Ok(None) => Err(CapError::Failed("the eval returned no result".into())),
        Err((code, why)) => Err(CapError::from_status(code, why)),
    }
}
