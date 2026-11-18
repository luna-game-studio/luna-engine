//! The tree the parser builds: each statement and expression form with its node and span,
//! the cover grammars, strictness, automatic semicolons, modules, functions from text,
//! goals and an eval's context.

use luna_js::syntax::ast::*;
use luna_js::syntax::{
    Arena, Context, Error, FunctionKind, Goal, Parsed, Source, Unbounded, parse,
};

fn parse_in<'a>(
    arena: &'a Arena,
    source: &'a Source<'_>,
    goal: Goal,
    context: &Context<'_>,
) -> Result<Parsed<'a>, String> {
    parse(arena, source, goal, context, &mut Unbounded).map_err(|error| match error {
        Error::Syntax(error) => error.message,
        Error::Exhausted(why) => format!("{why:?}"),
    })
}

fn parses(text: &str, goal: Goal) -> bool {
    error_of(text, goal).is_none()
}

fn error_of(text: &str, goal: Goal) -> Option<String> {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    parse_in(&arena, &source, goal, &Context::default()).err()
}

/// The name of a node's variant, from its `Debug` form.
fn variant(debug: String) -> String {
    debug.split(['(', ' ']).next().unwrap().to_string()
}

/// Runs `f` on the program `text` parses to as a script.
fn with_program<R>(text: &str, f: impl FnOnce(&Program) -> R) -> R {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let parsed = parse_in(&arena, &source, Goal::Script, &Context::default()).unwrap();
    f(&parsed.program)
}

fn slice(text: &str, span: Span) -> &str {
    &text[span.start as usize..span.end as usize]
}

#[test]
fn every_statement_form_has_its_node_and_span() {
    let forms = [
        ("{ a; }", "BlockStatement"),
        ("break;", "BreakStatement"),
        ("continue;", "ContinueStatement"),
        ("debugger;", "DebuggerStatement"),
        ("do a; while (b);", "DoWhileStatement"),
        (";", "EmptyStatement"),
        ("a + b;", "ExpressionStatement"),
        ("for (a in b) c;", "ForInStatement"),
        ("for (const a of b) c;", "ForOfStatement"),
        ("for (let i = 0; i < 1; i++) c;", "ForStatement"),
        ("if (a) b; else c;", "IfStatement"),
        ("l: a;", "LabeledStatement"),
        ("return a;", "ReturnStatement"),
        ("switch (a) { case 1: b; default: c; }", "SwitchStatement"),
        ("throw a;", "ThrowStatement"),
        ("try { a; } catch (e) { b; } finally { c; }", "TryStatement"),
        ("while (a) b;", "WhileStatement"),
        ("with (a) b;", "WithStatement"),
        ("var a = 1, [b] = c;", "VariableDeclaration"),
        ("function f(a, ...b) { return a; }", "FunctionDeclaration"),
        (
            "class C extends D { #x = 1; static { this.y = 2; } get z() { return 3; } }",
            "ClassDeclaration",
        ),
    ];
    for (text, name) in forms {
        // `break`, `continue` and `return` stand in a loop's block in a function.
        let wrapped = format!("function wrap() {{ while (0) {{ {text} }} }}");
        let at = wrapped.find(text).unwrap() as u32;
        with_program(&wrapped, |program| {
            let Statement::FunctionDeclaration(wrap) = &program.body[0] else {
                panic!()
            };
            let Statement::WhileStatement(outer) = &wrap.body.as_ref().unwrap().statements[0]
            else {
                panic!()
            };
            let Statement::BlockStatement(block) = &outer.body else {
                panic!()
            };
            let statement = &block.body[0];
            assert_eq!(variant(format!("{statement:?}")), name, "{text}");
            let span = statement.span();
            assert_eq!(
                (span.start - at, span.end - at),
                (0, text.len() as u32),
                "{text}"
            );
        });
    }
}

#[test]
fn every_expression_form_has_its_node_and_span() {
    let forms = [
        ("true", "BooleanLiteral"),
        ("null", "NullLiteral"),
        ("1.5", "NumericLiteral"),
        ("1n", "BigIntLiteral"),
        ("/a/g", "RegExpLiteral"),
        ("`a${b}c`", "TemplateLiteral"),
        ("a", "Identifier"),
        ("[a, , ...b]", "ArrayExpression"),
        ("(a, b) => a", "ArrowFunctionExpression"),
        ("a = b", "AssignmentExpression"),
        ("a + b", "BinaryExpression"),
        ("a(b, ...c)", "CallExpression"),
        ("a?.b.c()", "ChainExpression"),
        ("class {}", "ClassExpression"),
        ("a ? b : c", "ConditionalExpression"),
        ("function () {}", "FunctionExpression"),
        ("import('a')", "ImportExpression"),
        ("a ?? b", "LogicalExpression"),
        ("new A(b)", "NewExpression"),
        (
            "({ a, b: c, [d]: e, f() {}, get g() { return 1; }, ...h })",
            "ParenthesizedExpression",
        ),
        ("(a)", "ParenthesizedExpression"),
        ("a, b", "SequenceExpression"),
        ("a`b`", "TaggedTemplateExpression"),
        ("this", "ThisExpression"),
        ("-a", "UnaryExpression"),
        ("a++", "UpdateExpression"),
        ("a[b]", "ComputedMemberExpression"),
        ("a.b", "StaticMemberExpression"),
        ("'s'.length", "StaticMemberExpression"),
    ];
    for (text, name) in forms {
        let statement = format!("0, {text};");
        with_program(&statement, |program| {
            let Statement::ExpressionStatement(statement) = &program.body[0] else {
                panic!()
            };
            let Expression::SequenceExpression(sequence) = &statement.expression else {
                panic!()
            };
            let expression = match name {
                "SequenceExpression" => &statement.expression,
                _ => &sequence.expressions[1],
            };
            assert_eq!(variant(format!("{expression:?}")), name, "{text}");
            if name != "SequenceExpression" {
                assert_eq!(
                    slice(&format!("0, {text};"), expression.span()),
                    text,
                    "{text}"
                );
            }
        });
    }
    // The forms that need a context of their own.
    let in_context = [
        ("async function f() { await a; }", "AwaitExpression"),
        ("function* g() { yield a; }", "YieldExpression"),
        ("class C { #x; m(o) { #x in o; } }", "PrivateInExpression"),
        ("class C { #x; m() { this.#x; } }", "PrivateFieldExpression"),
        ("function f() { new.target; }", "NewTarget"),
        (
            "class C extends D { m() { super.m; } }",
            "StaticMemberExpression",
        ),
    ];
    for (text, name) in in_context {
        assert!(text.contains(name) || parses(text, Goal::Script), "{text}");
        let found = with_program(text, |program| {
            format!("{program:?}").contains(&format!("{name}("))
        });
        assert!(found, "{text} has a {name}");
    }
    let source = Source::new("import.meta").unwrap();
    let arena = Arena::new();
    let parsed = parse_in(&arena, &source, Goal::Module, &Context::default()).unwrap();
    assert!(format!("{:?}", parsed.program).contains("ImportMeta("));
}

#[test]
fn a_parenthesized_expression_is_a_node() {
    with_program("(a) = (b, c); ((d));", |program| {
        let Statement::ExpressionStatement(first) = &program.body[0] else {
            panic!()
        };
        let Expression::AssignmentExpression(assignment) = &first.expression else {
            panic!()
        };
        // The target is the identifier; the parentheses show in the assignment's span.
        assert!(matches!(
            assignment.left,
            AssignmentTarget::AssignmentTargetIdentifier(_)
        ));
        assert_eq!(
            (assignment.span.start, assignment.left.span().start),
            (0, 1)
        );
        let Expression::ParenthesizedExpression(right) = &assignment.right else {
            panic!()
        };
        assert!(matches!(
            right.expression,
            Expression::SequenceExpression(_)
        ));
        let Statement::ExpressionStatement(second) = &program.body[1] else {
            panic!()
        };
        let Expression::ParenthesizedExpression(outer) = &second.expression else {
            panic!()
        };
        assert!(matches!(
            outer.expression,
            Expression::ParenthesizedExpression(_)
        ));
        assert!(matches!(
            second.expression.without_parentheses(),
            Expression::Identifier(_)
        ));
    });
    // `(a?.b)()` keeps the chain inside its parentheses.
    with_program("(a?.b)()", |program| {
        let Statement::ExpressionStatement(statement) = &program.body[0] else {
            panic!()
        };
        let Expression::CallExpression(call) = &statement.expression else {
            panic!()
        };
        let Expression::ParenthesizedExpression(callee) = &call.callee else {
            panic!()
        };
        assert!(matches!(callee.expression, Expression::ChainExpression(_)));
    });
    for refused in [
        "({a}) = 1",
        "([a]) = 1",
        "(a, b) = 1",
        "() ",
        "(a,)",
        "(...a)",
    ] {
        assert!(!parses(refused, Goal::Script), "{refused}");
    }
}

#[test]
fn an_arrow_s_parameters_come_from_the_cover_once() {
    with_program("var f = (a, [b], {c = 1}, d = 2, ...e) => a;", |program| {
        let Statement::VariableDeclaration(declaration) = &program.body[0] else {
            panic!()
        };
        let Some(Expression::ArrowFunctionExpression(arrow)) = &declaration.declarations[0].init
        else {
            panic!()
        };
        let params = &arrow.params;
        assert_eq!(params.items.len(), 4);
        assert!(matches!(
            params.items[0].pattern,
            BindingPattern::BindingIdentifier(_)
        ));
        assert!(matches!(
            params.items[1].pattern,
            BindingPattern::ArrayPattern(_)
        ));
        assert!(matches!(
            params.items[2].pattern,
            BindingPattern::ObjectPattern(_)
        ));
        assert!(params.items[3].initializer.is_some());
        assert!(params.rest.is_some());
        assert_eq!(params.kind, FormalParameterKind::ArrowFormalParameters);
    });
    // The parameters are bindings of the arrow: what referred to them before `=>` no more.
    let source = Source::new("var f = (a, b = a) => b;").unwrap();
    let arena = Arena::new();
    let parsed = parse_in(&arena, &source, Goal::Script, &Context::default()).unwrap();
    let analysis = &parsed.analysis;
    let live: Vec<&str> = analysis
        .references()
        .filter(|(_, reference)| !reference.removed)
        .map(|(_, reference)| reference.name)
        .collect();
    assert_eq!(live, ["a", "b"]);
    let arrow_scope = analysis
        .references()
        .find(|(_, reference)| !reference.removed && reference.name == "a")
        .map(|(_, reference)| reference.scope)
        .unwrap();
    assert!(analysis.scope_flags(arrow_scope).is_arrow());
    // Async arrows, and what no parameter may be.
    assert!(parses(
        "var f = async (a, b) => a; var g = async a => a; async(a, b);",
        Goal::Script
    ));
    for refused in [
        "(a, (b)) => 1",
        "(a.b) => 1",
        "(a = yield) => 1; function* g() { (a = yield) => 1; }",
        "async function f() { (a = await 1) => 1; }",
        "async (await) => 1",
        "(...a, b) => 1",
        "(...a = 1) => 1",
        "(a, a) => 1",
        "({a: 1}) => 1",
    ] {
        let refused = refused.split("; ").last().unwrap();
        assert!(!parses(refused, Goal::Script), "{refused}");
    }
}

#[test]
fn an_object_literal_followed_by_eq_becomes_a_pattern() {
    with_program(
        "({ a, b: [c], d = 1, ...e } = f); [g, , h = 2, ...i] = j;",
        |program| {
            let Statement::ExpressionStatement(first) = &program.body[0] else {
                panic!()
            };
            let Expression::ParenthesizedExpression(parenthesized) = &first.expression else {
                panic!()
            };
            let Expression::AssignmentExpression(assignment) = &parenthesized.expression else {
                panic!()
            };
            let AssignmentTarget::ObjectAssignmentTarget(object) = &assignment.left else {
                panic!()
            };
            assert_eq!(object.properties.len(), 3);
            assert!(object.rest.is_some());
            let Statement::ExpressionStatement(second) = &program.body[1] else {
                panic!()
            };
            let Expression::AssignmentExpression(assignment) = &second.expression else {
                panic!()
            };
            let AssignmentTarget::ArrayAssignmentTarget(array) = &assignment.left else {
                panic!()
            };
            assert_eq!(array.elements.len(), 3);
            assert!(array.elements[1].is_none());
            assert!(array.rest.is_some());
        },
    );
    // `{ a = 1 }` and a second `__proto__` are patterns only.
    assert!(!parses("({ a = 1 });", Goal::Script));
    assert!(!parses("f({ a = 1 });", Goal::Script));
    assert!(parses("({ a = 1 } = {});", Goal::Script));
    assert!(parses("[{ a = 1 }] = [{}];", Goal::Script));
    assert!(!parses("({ __proto__: 1, __proto__: 2 });", Goal::Script));
    assert!(parses(
        "({ __proto__: a, __proto__: b } = {});",
        Goal::Script
    ));
    for refused in [
        "[...a, b] = c",
        "[...a,] = c",
        "({...a,} = c)",
        "({a: 1} = c)",
        "({a() {}} = c)",
        "[(a = 1)] = c",
    ] {
        assert!(!parses(refused, Goal::Script), "{refused}");
    }
}

#[test]
fn use_strict_rechecks_the_parameters_and_the_name() {
    assert!(parses("function eval(arguments) {}", Goal::Script));
    assert!(!parses("function eval() { 'use strict'; }", Goal::Script));
    assert!(!parses(
        "function f(arguments) { 'use strict'; }",
        Goal::Script
    ));
    assert!(!parses("function f(a, a) { 'use strict'; }", Goal::Script));
    assert!(!parses(
        "function f(static) { 'use strict'; }",
        Goal::Script
    ));
    assert!(!parses("function f(a = 1) { 'use strict'; }", Goal::Script));
    assert!(!parses("function f({a}) { 'use strict'; }", Goal::Script));
    assert!(parses("function f(a, a) {}", Goal::Script));
    assert!(!parses("function f(a, [a]) {}", Goal::Script));
    assert!(!parses("'use strict'; function f(a, a) {}", Goal::Script));
    // Strictness reaches the body's functions and classes are strict.
    assert!(!parses(
        "'use strict'; function f() { var static; }",
        Goal::Script
    ));
    assert!(!parses("class C { m() { var static; } }", Goal::Script));
    assert!(!parses(
        "class C extends (function () { with (a) {} }) {}",
        Goal::Script
    ));
}

#[test]
fn asi_ends_a_return_at_a_line_break() {
    with_program("function f() { return\na + b }", |program| {
        let Statement::FunctionDeclaration(f) = &program.body[0] else {
            panic!()
        };
        let statements = &f.body.as_ref().unwrap().statements;
        assert_eq!(statements.len(), 2);
        let Statement::ReturnStatement(ret) = &statements[0] else {
            panic!()
        };
        assert!(ret.argument.is_none());
    });
    assert!(parses("a\nb", Goal::Script));
    assert!(!parses("a b", Goal::Script));
    assert!(parses("do a; while (b) c", Goal::Script));
    assert!(
        parses("var a = 1\n(b)", Goal::Script),
        "a call, not two statements"
    );
    assert!(!parses("for (a\nb;;) {}", Goal::Script));
    assert!(parses("x\n++\ny", Goal::Script));
    assert!(!parses("throw\na", Goal::Script));
    assert!(parses("l: while (1) { continue\nl; }", Goal::Script));
}

#[test]
fn every_import_and_export_form_parses_with_its_attributes() {
    let text = "import 'a';
import b from 'b';
import * as c from 'c';
import { d, e as f, 'g h' as i, default as j } from 'd' with { type: 'json' };
import k, { l } from 'e';
import m, * as n from 'f';
export var o = 1;
export let p = 2;
export function q() {}
export class R {}
export async function s() {}
export { o as t, p as 'u v', q as r };
export * from 'g';
export * as w from 'h' with { 'type': 'json' };
export * as 'x y' from 'i';
export { z, z as aa, 'bb' as cc } from 'j';
export default class {}
import.meta;
await import('k', { with: { type: 'json' } });";
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let parsed = parse_in(&arena, &source, Goal::Module, &Context::default()).unwrap();
    let names: Vec<String> = parsed
        .program
        .body
        .iter()
        .map(|statement| variant(format!("{statement:?}")))
        .collect();
    assert_eq!(
        names,
        [
            "ImportDeclaration",
            "ImportDeclaration",
            "ImportDeclaration",
            "ImportDeclaration",
            "ImportDeclaration",
            "ImportDeclaration",
            "ExportDeclaration",
            "ExportDeclaration",
            "ExportDeclaration",
            "ExportDeclaration",
            "ExportDeclaration",
            "ExportNamedDeclaration",
            "ExportAllDeclaration",
            "ExportAllDeclaration",
            "ExportAllDeclaration",
            "ExportFromDeclaration",
            "ExportDefaultDeclaration",
            "ExpressionStatement",
            "ExpressionStatement",
        ]
    );
    let Statement::ImportDeclaration(import) = &parsed.program.body[3] else {
        panic!()
    };
    let with = import.with_clause.as_ref().unwrap();
    assert_eq!(with.with_entries.len(), 1);
    assert_eq!(import.specifiers.as_ref().unwrap().len(), 4);
    for refused in [
        "import { 'a' } from 'b';",
        "import { if } from 'b';",
        "export { 'a' };",
        "export { if };",
        "import a from 'b' with { type: 'json', type: 'json' };",
        "import source a from 'b';",
        "import defer * as a from 'b';",
        "export default var a = 1;",
        "import { a as '\\uD800' } from 'b';",
        "export { a as '\\uD800' }; var a;",
    ] {
        assert!(!parses(refused, Goal::Module), "{refused}");
    }
    // Imports and exports are a module's: no script's, and no block's.
    assert!(!parses("import a from 'b';", Goal::Script));
    assert!(!parses("{ export var a; }", Goal::Module));
    assert!(parses("import('a'); import.meta === 0 || 1;", Goal::Module));
    assert!(!parses("import.meta;", Goal::Script));
}

#[test]
fn a_function_from_text_parses_its_parameters_and_body_alone_and_together() {
    let check = |goal: Goal, text: &str| parses(text, goal);
    let parameters = |kind| Goal::FunctionParameters { kind };
    let body = |kind| Goal::FunctionBody { kind };
    assert!(check(parameters(FunctionKind::Normal), "a, b = 1, ...c"));
    assert!(check(parameters(FunctionKind::Normal), ""));
    assert!(!check(
        parameters(FunctionKind::Normal),
        "a) { }; (function ("
    ));
    assert!(!check(parameters(FunctionKind::Generator), "a = yield"));
    assert!(!check(parameters(FunctionKind::Async), "await"));
    assert!(check(body(FunctionKind::Normal), "return a + new.target"));
    assert!(!check(body(FunctionKind::Normal), "}); (function () {"));
    assert!(check(body(FunctionKind::Generator), "yield 1"));
    assert!(check(body(FunctionKind::Async), "await 1"));
    assert!(!check(body(FunctionKind::Normal), "super.x"));
    // Together, as a function declaration of a script.
    assert!(check(
        Goal::Script,
        "function anonymous(a, b = 1, ...c\n) {\nreturn a\n}"
    ));
    // The parameters' tree is the function's.
    let source = Source::new("a, [b]").unwrap();
    let arena = Arena::new();
    let parsed = parse_in(
        &arena,
        &source,
        parameters(FunctionKind::Normal),
        &Context::default(),
    )
    .unwrap();
    let Statement::ExpressionStatement(statement) = &parsed.program.body[0] else {
        panic!()
    };
    let Expression::FunctionExpression(function) = &statement.expression else {
        panic!()
    };
    assert_eq!(function.params.items.len(), 2);
}

#[test]
fn return_at_top_level_parses_only_when_the_goal_allows_it() {
    assert!(!parses("return 1;", Goal::Script));
    assert!(!parses("return 1;", Goal::Module));
    assert!(!parses("return 1;", Goal::Eval { strict: false }));
    assert!(parses("return 1;", Goal::ModuleWithReturn));
    assert!(parses("var a = await 1;", Goal::Module));
    assert!(!parses("var a = await 1;", Goal::Script));
}

#[test]
fn a_module_with_return_imports_awaits_and_returns_at_top_level_in_strict_code() {
    let body = "import { a } from \"m\";\nconst b = await a;\nreturn b;";
    assert!(parses(body, Goal::ModuleWithReturn));
    assert!(!parses("with (a) {}", Goal::ModuleWithReturn));
    assert!(!parses("return 1;", Goal::Module));
}

#[test]
fn an_eval_s_context_allows_new_target_super_and_private_names() {
    let eval = Goal::Eval { strict: false };
    let with = |text: &str, context: Context| {
        let source = Source::new(text).unwrap();
        let arena = Arena::new();
        parse_in(&arena, &source, eval, &context).err()
    };
    let none = Context::default();
    let has_x = |name: &str| name == "x";
    for (text, context) in [
        (
            "new.target",
            Context {
                new_target: true,
                ..none
            },
        ),
        (
            "super.m()",
            Context {
                super_property: true,
                ..none
            },
        ),
        (
            "super()",
            Context {
                super_call: true,
                ..none
            },
        ),
        (
            "this.#x",
            Context {
                private: Some(&has_x),
                ..none
            },
        ),
        (
            "#x in this",
            Context {
                private: Some(&has_x),
                ..none
            },
        ),
        (
            "() => new.target",
            Context {
                new_target: true,
                ..none
            },
        ),
    ] {
        assert!(with(text, Context::default()).is_some(), "{text} alone");
        assert_eq!(with(text, context), None, "{text} in its context");
    }
    // What the context does not reach: a function of the eval's code has its own.
    let super_property = Context {
        super_property: true,
        ..none
    };
    assert!(with("(function () { super.m(); })", super_property).is_some());
    assert!(
        with(
            "this.#y",
            Context {
                private: Some(&has_x),
                ..none
            }
        )
        .is_some()
    );
    let field = Context {
        in_field_initializer: true,
        ..none
    };
    assert!(with("arguments", field).is_some());
    assert!(with("(function () { arguments; })", field).is_none());
    // A strict eval is strict code.
    assert!(error_of("with (a) {}", Goal::Eval { strict: true }).is_some());
}
