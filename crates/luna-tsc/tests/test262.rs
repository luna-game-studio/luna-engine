//! The test262 tests of the built-ins the compiled subset admits, vendored under `tests/test262/`
//! with test262's licence and harness (the commit is in `tests/test262/UPSTREAM`). Each test is
//! the body of a capability of one module, with the harness in the subset's form; a test whose
//! capability compiles runs interpreted (QuickJS-NG with `luna.math`) and compiled and must pass
//! in both. Every other test is skipped with its reason, listed in `tests/test262/skipped.lock`,
//! and the count may only fall.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::*;
use luna_app::ModuleState;
use luna_tsc::Form;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, BinaryOperator, CallExpression, Expression, NewExpression, UnaryOperator,
    VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType, Span};
use serde_json::json;

/// The vendored files.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/test262")
}

/// `harness/assert.js` and `harness/sta.js` in the compiled subset: `assert.sameValue` of
/// numbers (`sameValue`) and of booleans (`sameBool`), `assert.notSameValue`, `assert` (`ok`),
/// `assert.compareArray` of arrays of numbers and `Test262Error` (a `FAILED` status), with
/// test262's messages.
const HARNESS: &str = r#"import { capability, Status } from "luna";
import type { CapabilityContext } from "luna";

function sameValue(actual: number, expected: number): void {
  if (actual === expected) {
    if (actual !== 0 || 1 / actual === 1 / expected) return;
  } else if (actual !== actual && expected !== expected) {
    return;
  }
  throw new Status("FAILED", `Expected SameValue(«${actual}», «${expected}») to be true`);
}

function notSameValue(actual: number, unexpected: number): void {
  if (actual === unexpected) {
    if (actual !== 0 || 1 / actual === 1 / unexpected) {
      throw new Status("FAILED", `Expected SameValue(«${actual}», «${unexpected}») to be false`);
    }
  } else if (actual !== actual && unexpected !== unexpected) {
    throw new Status("FAILED", `Expected SameValue(«${actual}», «${unexpected}») to be false`);
  }
}

function sameBool(actual: boolean, expected: boolean): void {
  if (actual !== expected) {
    throw new Status("FAILED", `Expected SameValue(«${actual}», «${expected}») to be true`);
  }
}

function ok(value: boolean): void {
  if (!value) throw new Status("FAILED", "Expected true but got false");
}

function compareArray(actual: number[], expected: number[]): void {
  if (actual.length !== expected.length) {
    throw new Status("FAILED", `Actual and expected should have the same contents (${actual.length} and ${expected.length} elements)`);
  }
  for (let k = 0; k < actual.length; k++) {
    const a = actual[k] ?? 0, e = expected[k] ?? 0;
    const same = a === e ? a !== 0 || 1 / a === 1 / e : a !== a && e !== e;
    if (!same) {
      throw new Status("FAILED", `Actual and expected should have the same contents («${a}» and «${e}» at ${k})`);
    }
  }
}

"#;

/// The module's name; test `k` is its capability `t.t262.t<k>`.
const MODULE: &str = "t.t262";

/// A vendored test: its path under `test/` and its source.
struct Test {
    path: String,
    source: String,
}

/// Every vendored test, by path.
fn tests() -> Vec<Test> {
    fn walk_dir(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).expect("the vendored tests") {
            let p = e.expect("a directory entry").path();
            if p.is_dir() {
                walk_dir(&p, out);
            } else if p.extension().is_some_and(|x| x == "js") {
                out.push(p);
            }
        }
    }
    let base = root().join("test");
    let mut paths = Vec::new();
    walk_dir(&base, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|p| Test {
            path: p.strip_prefix(&base).unwrap().display().to_string(),
            source: std::fs::read_to_string(&p).unwrap(),
        })
        .collect()
}

/// The values of key `key` of a test's front matter: an inline `[a, b]` list or a `- a` list.
fn front(source: &str, key: &str) -> Option<Vec<String>> {
    let start = source.find("/*---")?;
    let end = source[start..].find("---*/")? + start;
    let mut lines = source[start..end].lines();
    let head = format!("{key}:");
    let first = lines.find(|l| l.trim_start().starts_with(&head))?;
    let rest = first.trim_start()[head.len()..].trim();
    if let Some(list) = rest.strip_prefix('[') {
        let list = list.trim_end_matches(']');
        let items = list.split(',').map(|s| s.trim().to_string());
        return Some(items.filter(|s| !s.is_empty()).collect());
    }
    if !rest.is_empty() {
        return Some(vec![rest.to_string()]);
    }
    let items = lines.map_while(|l| l.trim_start().strip_prefix("- ").map(str::to_string));
    Some(items.collect())
}

/// Why the test does not run in a module with the subset's harness, from its front matter.
fn outside(source: &str) -> Option<String> {
    if front(source, "negative").is_some() {
        return Some("expects an error at parse or at run".into());
    }
    let flags = front(source, "flags").unwrap_or_default();
    for (flag, why) in [
        ("raw", "runs without the harness"),
        ("noStrict", "runs only in sloppy mode"),
        ("async", "is asynchronous"),
    ] {
        if flags.iter().any(|f| f == flag) {
            return Some(why.into());
        }
    }
    let includes = front(source, "includes").unwrap_or_default();
    let more = includes
        .iter()
        .find(|i| !["assert.js", "sta.js", "compareArray.js"].contains(&i.as_str()));
    more.map(|i| format!("includes `{i}`"))
}

/// The edits that put a test in the subset's harness: `assert.sameValue(a, b, m)` to
/// `sameValue(a, b)` (or `sameBool`), `assert.notSameValue(a, b, m)` to `notSameValue(a, b)`,
/// `assert(c, m)` to `ok(c)`, `new Test262Error(m)` to `new Status("FAILED", m)` and `var` to
/// `let`.
struct Harness<'s> {
    source: &'s str,
    edits: Vec<(Span, String)>,
}

impl Harness<'_> {
    fn text(&self, a: &Argument) -> &str {
        a.span().source_text(self.source)
    }
}

/// Whether `e` is a boolean by its form: a literal, a negation, a comparison or a predicate.
fn boolean(e: &Expression) -> bool {
    match e.without_parentheses() {
        Expression::BooleanLiteral(_) => true,
        Expression::UnaryExpression(u) => u.operator == UnaryOperator::LogicalNot,
        Expression::BinaryExpression(b) => matches!(
            b.operator,
            BinaryOperator::LessThan
                | BinaryOperator::LessEqualThan
                | BinaryOperator::GreaterThan
                | BinaryOperator::GreaterEqualThan
                | BinaryOperator::Equality
                | BinaryOperator::Inequality
                | BinaryOperator::StrictEquality
                | BinaryOperator::StrictInequality
        ),
        Expression::CallExpression(c) => c.callee.as_member_expression().is_some_and(|m| {
            m.static_property_name()
                .is_some_and(|p| p.starts_with("is"))
        }),
        _ => false,
    }
}

impl<'a> Visit<'a> for Harness<'_> {
    fn visit_call_expression(&mut self, c: &CallExpression<'a>) {
        let args: Vec<&Argument> = c.arguments.iter().collect();
        let named = match &c.callee {
            Expression::Identifier(id) if id.name == "assert" && !args.is_empty() => {
                Some(format!("ok({})", self.text(args[0])))
            }
            Expression::StaticMemberExpression(m)
                if matches!(&m.object, Expression::Identifier(o) if o.name == "assert")
                    && args.len() >= 2 =>
            {
                let (a, b) = (self.text(args[0]), self.text(args[1]));
                let bools = [args[0], args[1]]
                    .iter()
                    .any(|x| x.as_expression().is_some_and(boolean));
                match m.property.name.as_str() {
                    "sameValue" if bools => Some(format!("sameBool({a}, {b})")),
                    "sameValue" => Some(format!("sameValue({a}, {b})")),
                    "notSameValue" => Some(format!("notSameValue({a}, {b})")),
                    "compareArray" => Some(format!("compareArray({a}, {b})")),
                    _ => None,
                }
            }
            _ => None,
        };
        match named {
            Some(text) => self.edits.push((c.span, text)),
            None => walk::walk_call_expression(self, c),
        }
    }

    fn visit_new_expression(&mut self, n: &NewExpression<'a>) {
        if matches!(&n.callee, Expression::Identifier(id) if id.name == "Test262Error") {
            let message = n.arguments.first().map(|a| format!(", {}", self.text(a)));
            let text = format!("new Status(\"FAILED\"{})", message.unwrap_or_default());
            self.edits.push((n.span, text));
        } else {
            walk::walk_new_expression(self, n);
        }
    }

    fn visit_variable_declaration(&mut self, d: &VariableDeclaration<'a>) {
        if d.kind == VariableDeclarationKind::Var {
            let at = d.span.start;
            self.edits.push((Span::new(at, at + 3), "let".into()));
        }
        walk::walk_variable_declaration(self, d);
    }
}

/// The test's code with the subset's harness, or why it does not parse as a module.
fn rewrite(source: &str) -> Result<String, String> {
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, source, SourceType::mjs()).parse();
    if let Some(e) = parsed.diagnostics.errors().next() {
        return Err(format!("does not parse as a module: {}", e.message));
    }
    let mut h = Harness {
        source,
        edits: Vec::new(),
    };
    h.visit_program(&parsed.program);
    let mut text = source.to_string();
    h.edits.sort_by_key(|(s, _)| std::cmp::Reverse(s.start));
    for (span, with) in h.edits {
        text.replace_range(span.start as usize..span.end as usize, &with);
    }
    // A `var` declared twice is a `let` declared twice.
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, &text, SourceType::mjs()).parse();
    let checked = SemanticBuilder::new_compiler().build(&parsed.program);
    if let Some(e) = checked.diagnostics.errors().next() {
        return Err(format!("does not load with `let` for `var`: {}", e.message));
    }
    Ok(text)
}

/// A module with the harness and capability `t.t262.t<k>` of each of `bodies`, with its key.
fn module(bodies: &[&str]) -> (String, Vec<String>) {
    let mut source = format!("{HARNESS}export function load(): void {{\n");
    let mut keys = Vec::new();
    for (k, body) in bodies.iter().enumerate() {
        let id = format!("{MODULE}.t{k}");
        source.push_str(&format!(
            "  capability({{ id: \"{id}\", effects: \"mutating\", summary: \"A test262 test.\", args: {{}} }},\n    (cx: CapabilityContext) => {{\n{body}\n    }});\n"
        ));
        keys.push(format!("main.ts#load/capability[{id}]"));
    }
    source.push_str("}\n");
    (source, keys)
}

/// Each test's code with the subset's harness, or why it is skipped.
fn classify(tests: &[Test]) -> Vec<Result<String, String>> {
    tests
        .iter()
        .map(|t| {
            if let Some(why) = outside(&t.source) {
                return Err(why);
            }
            let body = rewrite(&t.source)?;
            let (source, keys) = module(&[&body]);
            let m = luna_tsc::Module {
                name: MODULE.into(),
                files: vec![("main.ts".into(), source)],
                contracts: Vec::new(),
                provides: Vec::new(),
            };
            let out = luna_tsc::compile(&m).map_err(|e| {
                let first = e.lines().next().unwrap_or_default().to_string();
                format!("does not compile: {first}")
            })?;
            let e = out.entry(&keys[0]).ok_or("has no capability")?;
            match (e.form, e.reason) {
                (Form::Compiled, _) => Ok(body),
                (_, Some(r)) => Err(format!("{}: {}", r.name(), e.detail)),
                (_, None) => Err("runs interpreted".into()),
            }
        })
        .collect()
}

/// The skipped tests with their reasons, as `skipped.lock` lists them: `<path>: <reason>`.
fn skipped(tests: &[Test], classes: &[Result<String, String>]) -> BTreeMap<String, String> {
    let skips = tests.iter().zip(classes);
    let skips = skips.filter_map(|(t, c)| {
        let why = c.as_ref().err()?;
        Some((t.path.clone(), why.replace('\n', " ")))
    });
    skips.collect()
}

#[test]
fn the_test262_subset_passes_in_every_form() {
    let tests = tests();
    let classes = classify(&tests);
    let admitted: Vec<(&Test, &str)> = tests
        .iter()
        .zip(&classes)
        .filter_map(|(t, c)| c.as_deref().ok().map(|b| (t, b)))
        .collect();
    assert!(admitted.len() >= 100, "{} admitted", admitted.len());
    // Last, a test that calls every helper and must fail, so a harness that passes everything
    // fails this.
    let wrong = "ok(true); sameBool(false, false); notSameValue(1, 2); compareArray([0, 1], [0, 1]); sameValue(0, -0);";
    let names = admitted
        .iter()
        .map(|(t, _)| t.path.as_str())
        .chain(["a wrong value"]);
    let names: Vec<&str> = names.collect();
    let bodies: Vec<&str> = admitted.iter().map(|(_, b)| *b).chain([wrong]).collect();
    let (source, keys) = module(&bodies);
    let built = build(MODULE, &source).unwrap_or_else(|e| panic!("{e}"));
    for key in &keys {
        let e = built.output.entry(key).expect("every capability");
        assert_eq!(e.form, Form::Compiled, "{key}: {}", e.detail);
    }
    // The harness compiles too, so the comparisons are compiled code's.
    for helper in [
        "sameValue",
        "notSameValue",
        "sameBool",
        "ok",
        "compareArray",
    ] {
        let e = built.output.entry(&format!("main.ts#{helper}"));
        let form = e.map(|e| (e.form, e.detail.as_str()));
        assert_eq!(
            form.map(|f| f.0),
            Some(Form::Compiled),
            "{helper}: {form:?}"
        );
    }
    let run = |form: Run| {
        let mut app = app_in(MODULE, &source, form);
        let mut results = Vec::new();
        for (k, name) in names.iter().enumerate() {
            let r = result(app.invoke(&format!("{MODULE}.t{k}"), json!({})));
            let (state, error) = fault(&mut app, MODULE);
            assert_eq!(state, Some(ModuleState::Enabled), "{name}: {error}");
            results.push(format!("{name}: {r}"));
        }
        // The tests whose handler ran the typed tier's code: it keeps one with an array
        // interpreted, and that one enters the harness's helpers it calls.
        let d = app.invoke("script.describe", json!({ "module": MODULE }));
        let d = d.unwrap();
        let tiered = (d["functions"].as_array().into_iter().flatten())
            .filter(|f| f["form"] == "jit" && keys.iter().any(|k| f["key"] == *k))
            .count();
        (results, tiered as u64)
    };
    let (mut interpreted, _) = run(Run::Interpreted);
    for form in [Run::Library(&built.library), Run::Tier] {
        let before = luna_script::testing::compiled_calls();
        let (results, tiered) = run(form);
        assert_eq!(results, interpreted, "{}", form.name());
        let calls = luna_script::testing::compiled_calls() - before;
        match form {
            Run::Tier => {
                assert!(tiered >= 100, "{tiered} tests ran the typed tier's code");
                assert!(calls >= tiered, "{calls} calls ran the typed tier");
            }
            _ => assert_eq!(calls, names.len() as u64, "calls that ran {}", form.name()),
        }
    }
    let last = interpreted.pop().expect("the wrong value");
    assert!(
        last.contains("Expected SameValue(«0», «0») to be true"),
        "{last}"
    );
    let failed: Vec<&String> = interpreted
        .iter()
        .filter(|r| !r.ends_with(": ok null"))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn the_count_of_skipped_tests_does_not_grow() {
    let tests = tests();
    let now = skipped(&tests, &classify(&tests));
    let lock = root().join("skipped.lock");
    let listed: BTreeMap<String, String> = std::fs::read_to_string(&lock)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(": ").map(|(p, w)| (p.into(), w.into())))
        .collect();
    let text: String = now.iter().map(|(p, w)| format!("{p}: {w}\n")).collect();
    if std::env::var_os("LUNA_TEST262_LOCK").is_some() {
        std::fs::write(&lock, text).unwrap();
        return;
    }
    let new: Vec<_> = now.keys().filter(|p| !listed.contains_key(*p)).collect();
    assert!(
        new.is_empty(),
        "skipped and not in skipped.lock (LUNA_TEST262_LOCK=1 rewrites it): {new:#?}"
    );
    assert!(
        now.len() <= listed.len(),
        "{} > {}",
        now.len(),
        listed.len()
    );
}
