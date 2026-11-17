//! test262's parse and resolution phases on the parser alone: every file of the ES2025 scope
//! (`language`, `built-ins`, `annexB`) meant to parse parses in every mode it runs in, a
//! module with the modules it imports, whose imports resolve; and every file meant to fail
//! to parse or to resolve is refused. Needs the cache `tools/fetch-js-sources.sh` fills.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use luna_js::regexp::{Budget as RegExpBudget, Flags, Program};
use luna_js::syntax::ast::RegExpLiteral;
use luna_js::syntax::module::{ExportImportName, ImportName, ModuleRecord};
use luna_js::syntax::visit::Visit;
use luna_js::syntax::{Arena, Context, Error, Goal, Source, Unbounded, parse};
use luna_js::testing::test262::{Run, metadata};

/// The checkout of test262.
fn test262() -> &'static Path {
    static CHECKOUT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    CHECKOUT.get_or_init(|| Run::at_the_pin().unwrap().test262)
}

/// The tests in scope, with their texts.
fn in_scope() -> Vec<(String, String)> {
    let run = Run::at_the_pin().unwrap_or_else(|missing| panic!("{missing}"));
    let scope = run.scope().unwrap();
    scope
        .into_iter()
        .filter(|path| !path.starts_with("test/intl402/"))
        .map(|path| {
            let text = fs::read_to_string(run.test262.join(&path)).unwrap();
            (path, text)
        })
        .collect()
}

/// The first regular expression literal whose pattern the engine's compiler refuses: their
/// bodies are the engine's to check, as `luna-js` does when it compiles the code around.
struct Patterns(Option<String>);

impl<'a> Visit<'a> for Patterns {
    fn visit_reg_exp_literal(&mut self, it: &'a RegExpLiteral<'a>) {
        if self.0.is_some() {
            return;
        }
        let pattern: Vec<u16> = Source::from_wtf8(it.pattern)
            .unwrap()
            .to_utf16(0, it.pattern.len() as u32);
        let flags: Vec<u16> = it.flags.encode_utf16().collect();
        let flags = match Flags::parse(&flags) {
            Ok(flags) => flags,
            Err(error) => {
                self.0 = Some(error.message.to_string());
                return;
            }
        };
        let mut budget = RegExpBudget {
            fuel: u64::MAX,
            memory: u64::MAX,
        };
        if let Ok(Err(error)) = Program::compile(&pattern, flags, &mut budget) {
            self.0 = Some(format!("invalid regular expression: {}", error.message));
        }
    }
}

/// Whether `text` parses as `goal`, and the error's message when it does not; a module's
/// record.
fn parses(text: &str, goal: Goal) -> Result<Option<Module>, String> {
    let source = Source::new(text).map_err(|error| format!("{error:?}"))?;
    let arena = Arena::new();
    let context = Context::default();
    match parse(&arena, &source, goal, &context, &mut Unbounded) {
        Ok(parsed) => {
            let mut patterns = Patterns(None);
            patterns.visit_program(&parsed.program);
            if let Some(why) = patterns.0 {
                return Err(why);
            }
            Ok((goal == Goal::Module).then(|| {
                let record = ModuleRecord::new(&arena, &mut Unbounded, &parsed.program).unwrap();
                Module::of(&record)
            }))
        }
        Err(Error::Syntax(error)) => Err(format!("{} at {}", error.message, error.span.start)),
        Err(Error::Exhausted(why)) => Err(format!("{why:?}")),
    }
}

/// A module's record, its requests by specifier.
#[derive(Default)]
struct Module {
    requests: Vec<(String, Vec<(String, String)>)>,
    /// Each import: its request and the name it imports (`None` for the namespace).
    imports: Vec<(usize, Option<String>)>,
    locals: Vec<String>,
    /// Each indirect export: its name, its request and the name it imports there (`None`
    /// for all of it).
    indirect: Vec<(String, usize, Option<String>)>,
    stars: Vec<usize>,
}

impl Module {
    fn of(record: &ModuleRecord) -> Module {
        let text = |units: &[u16]| String::from_utf16_lossy(units);
        let requests = record.requests.iter().map(|request| {
            let attributes = request.attributes.iter();
            let attributes = attributes.map(|(key, value)| (text(key), text(value)));
            (text(request.specifier), attributes.collect())
        });
        let imports = record
            .imports
            .iter()
            .map(|import| match import.import_name {
                ImportName::Name(name) => (import.request, Some(name.name.to_string())),
                ImportName::Namespace => (import.request, None),
            });
        let locals = record.local_exports.iter();
        let indirect = record.indirect_exports.iter().map(|entry| {
            let name = match entry.import_name {
                Some(ExportImportName::Name(name)) => Some(name.name.to_string()),
                _ => None,
            };
            let export = entry.export_name.unwrap().name.to_string();
            (export, entry.request.unwrap(), name)
        });
        Module {
            requests: requests.collect(),
            imports: imports.collect(),
            locals: locals
                .map(|entry| entry.export_name.unwrap().name.to_string())
                .collect(),
            indirect: indirect.collect(),
            stars: record
                .star_exports
                .iter()
                .map(|entry| entry.request.unwrap())
                .collect(),
        }
    }
}

/// What ECMA-262's ResolveExport finds.
#[derive(Clone, PartialEq, Debug)]
enum Resolution {
    None,
    Ambiguous,
    /// The module and its binding, `None` for its namespace.
    Binding(PathBuf, Option<String>),
}

/// A module graph: each module by its file, loaded and parsed.
struct Graph(HashMap<PathBuf, Module>);

impl Graph {
    /// Loads what `module`, the file `path`, requests, and what those request, failing on
    /// a module that is missing, does not parse, or has an attribute no host supports.
    fn load(path: &Path, module: Module) -> Result<Graph, String> {
        let mut graph = Graph(HashMap::new());
        let mut pending = vec![(path.to_path_buf(), module)];
        while let Some((path, module)) = pending.pop() {
            for (specifier, attributes) in &module.requests {
                let file = path.parent().unwrap().join(specifier);
                let json = match &attributes[..] {
                    [] => false,
                    [(key, value)] if key == "type" && value == "json" => true,
                    _ => {
                        return Err(format!(
                            "{specifier}: unsupported attributes {attributes:?}"
                        ));
                    }
                };
                if graph.0.contains_key(&file) || pending.iter().any(|(p, _)| *p == file) {
                    continue;
                }
                let text =
                    fs::read_to_string(&file).map_err(|error| format!("{specifier}: {error}"))?;
                let loaded = match json {
                    true => {
                        json_value(&mut text.trim().chars().peekable())
                            .filter(|rest| rest.trim().is_empty())
                            .ok_or(format!("{specifier}: not JSON"))?;
                        Module {
                            locals: vec!["default".to_string()],
                            ..Module::default()
                        }
                    }
                    false => parses(&text, Goal::Module)
                        .map_err(|why| format!("{specifier}: {why}"))?
                        .unwrap(),
                };
                pending.push((file, loaded));
            }
            graph.0.insert(path, module);
        }
        Ok(graph)
    }

    fn file_of(&self, module: &Path, request: usize) -> PathBuf {
        module
            .parent()
            .unwrap()
            .join(&self.0[module].requests[request].0)
    }

    /// ECMA-262's ResolveExport.
    fn resolve(&self, module: &Path, name: &str, seen: &mut Vec<(PathBuf, String)>) -> Resolution {
        if seen.iter().any(|(m, n)| m == module && n == name) {
            return Resolution::None;
        }
        seen.push((module.to_path_buf(), name.to_string()));
        let record = &self.0[module];
        if record.locals.iter().any(|local| local == name) {
            return Resolution::Binding(module.to_path_buf(), Some(name.to_string()));
        }
        for (export, request, import) in &record.indirect {
            if export == name {
                let imported = self.file_of(module, *request);
                return match import {
                    None => Resolution::Binding(imported, None),
                    Some(import) => self.resolve(&imported, import, seen),
                };
            }
        }
        if name == "default" {
            return Resolution::None;
        }
        let mut found = Resolution::None;
        for request in &record.stars {
            let imported = self.file_of(module, *request);
            match self.resolve(&imported, name, seen) {
                Resolution::Ambiguous => return Resolution::Ambiguous,
                Resolution::None => {}
                resolution if found == Resolution::None => found = resolution,
                resolution if resolution != found => return Resolution::Ambiguous,
                _ => {}
            }
        }
        found
    }

    /// ECMA-262's InitializeEnvironment's checks: every indirect export and every import of
    /// a name resolves to one binding.
    fn link(&self) -> Result<(), String> {
        for (path, module) in &self.0 {
            for (export, _, _) in &module.indirect {
                if !matches!(
                    self.resolve(path, export, &mut Vec::new()),
                    Resolution::Binding(..)
                ) {
                    return Err(format!(
                        "{}: export {export} does not resolve",
                        path.display()
                    ));
                }
            }
            for (request, import) in &module.imports {
                if let Some(name) = import {
                    let imported = self.file_of(path, *request);
                    if !matches!(
                        self.resolve(&imported, name, &mut Vec::new()),
                        Resolution::Binding(..)
                    ) {
                        return Err(format!(
                            "{}: import {name} does not resolve",
                            path.display()
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Reads one JSON value from `text`, returning what follows it.
fn json_value(text: &mut std::iter::Peekable<std::str::Chars>) -> Option<String> {
    fn space(text: &mut std::iter::Peekable<std::str::Chars>) {
        while text
            .next_if(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
            .is_some()
        {}
    }
    fn string(text: &mut std::iter::Peekable<std::str::Chars>) -> Option<()> {
        (text.next()? == '"').then_some(())?;
        loop {
            match text.next()? {
                '"' => return Some(()),
                '\\' => {
                    if text.next()? == 'u' {
                        for _ in 0..4 {
                            text.next().filter(char::is_ascii_hexdigit)?;
                        }
                    }
                }
                c if (c as u32) < 0x20 => return None,
                _ => {}
            }
        }
    }
    fn value(text: &mut std::iter::Peekable<std::str::Chars>) -> Option<()> {
        space(text);
        match *text.peek()? {
            '{' | '[' => {
                let close = if text.next()? == '{' { '}' } else { ']' };
                space(text);
                if text.next_if_eq(&close).is_some() {
                    return Some(());
                }
                loop {
                    if close == '}' {
                        space(text);
                        string(text)?;
                        space(text);
                        (text.next()? == ':').then_some(())?;
                    }
                    value(text)?;
                    space(text);
                    match text.next()? {
                        ',' => continue,
                        c if c == close => return Some(()),
                        _ => return None,
                    }
                }
            }
            '"' => string(text),
            _ => {
                let word: String = std::iter::from_fn(|| {
                    text.next_if(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '.'))
                })
                .collect();
                let number = word.parse::<f64>().is_ok() && !word.starts_with(['+', '.']);
                (matches!(&word[..], "true" | "false" | "null") || number).then_some(())
            }
        }
    }
    value(text)?;
    Some(text.collect())
}

/// How a test ran: `Ok` when the parser did what the test expects, else why not.
fn check(path: &str, text: &str) -> (bool, Result<(), String>) {
    let metadata = metadata(text);
    let flag = |name: &str| metadata.flags.iter().any(|flag| flag == name);
    let goal = if flag("module") {
        Goal::Module
    } else {
        Goal::Script
    };
    let modes: &[bool] = match () {
        () if flag("raw") || flag("module") || flag("noStrict") => &[false],
        () if flag("onlyStrict") => &[true],
        () => &[false, true],
    };
    let negative =
        matches!(&metadata.negative, Some((phase, _)) if phase == "parse" || phase == "resolution");
    for strict in modes {
        let text = match strict {
            true => format!("\"use strict\";\n{text}"),
            false => text.to_string(),
        };
        // A test may run long or deep: give it room.
        let parsed = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, || parses(&text, goal))
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(format!("the parser panicked on {path}")))
        });
        let parsed = parsed.and_then(|module| match module {
            Some(module) => Graph::load(&test262().join(path), module)?.link(),
            None => Ok(()),
        });
        let mode = if *strict { "strict" } else { "sloppy" };
        match (negative, parsed) {
            (true, Ok(())) => return (true, Err(format!("{mode}: parsed"))),
            (false, Err(why)) => return (false, Err(format!("{mode}: {why}"))),
            _ => {}
        }
    }
    (negative, Ok(()))
}

/// Failures by path, with why.
type Failures = Vec<(String, String)>;

/// Runs every test in scope; the failures of the tests meant to parse and of those meant
/// not to, by path.
fn run_all() -> (Failures, Failures, usize) {
    let tests = in_scope();
    let next = AtomicUsize::new(0);
    let failures = Mutex::new((Vec::new(), Vec::new()));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some((path, text)) = tests.get(index) else {
                        break;
                    };
                    let (negative, result) = check(path, text);
                    if let Err(why) = result {
                        let mut failures = failures.lock().unwrap();
                        let list = if negative {
                            &mut failures.1
                        } else {
                            &mut failures.0
                        };
                        list.push((path.clone(), why));
                    }
                }
            });
        }
    });
    let (mut positive, mut negative) = failures.into_inner().unwrap();
    positive.sort();
    negative.sort();
    (positive, negative, tests.len())
}

fn report(failures: &[(String, String)]) -> String {
    if let Some(path) = std::env::var_os("SYNTAX_TEST262_FAILURES") {
        let all: String = failures
            .iter()
            .map(|(path, why)| format!("{path}\t{why}\n"))
            .collect();
        let _ = fs::write(path, all);
    }
    let mut text = String::new();
    for (path, why) in failures.iter().take(60) {
        text.push_str(&format!("{path}: {why}\n"));
    }
    text
}

/// The run, once for the tests of this file.
fn results() -> &'static (Failures, Failures, usize) {
    static RESULTS: std::sync::OnceLock<(Failures, Failures, usize)> = std::sync::OnceLock::new();
    RESULTS.get_or_init(run_all)
}

#[test]
fn every_other_test_in_scope_parses_and_resolves() {
    let (positive, _, count) = results();
    assert!(*count > 40_000, "{count} tests in scope");
    assert!(
        positive.is_empty(),
        "{} tests meant to parse and resolve do not:\n{}",
        positive.len(),
        report(positive)
    );
}

#[test]
fn every_negative_parse_or_resolution_test_in_scope_is_refused() {
    let (_, negative, _) = results();
    assert!(
        negative.is_empty(),
        "{} tests meant to fail to parse or to resolve do not:\n{}",
        negative.len(),
        report(negative)
    );
}
