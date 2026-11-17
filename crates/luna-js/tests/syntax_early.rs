//! The early errors the analysis finds, one test a rule: each refused text fails with its
//! message at its place, and the texts beside it that the rule allows parse.

use luna_js::syntax::{Arena, Context, Error, Goal, Source, Unbounded, parse};

/// The error `text` fails with as `goal`: its message and the text where it is.
fn error_of(text: &str, goal: Goal) -> Option<(String, String)> {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    match parse(&arena, &source, goal, &Context::default(), &mut Unbounded) {
        Ok(_) => None,
        Err(Error::Syntax(error)) => {
            let at = &text[error.span.start as usize..error.span.end as usize];
            Some((error.message, at.to_string()))
        }
        Err(Error::Exhausted(why)) => panic!("{why:?}"),
    }
}

/// Each refused text fails with a message starting `message`, at the text `at`; each
/// allowed text parses.
fn rule(goal: Goal, message: &str, refused: &[(&str, &str)], allowed: &[&str]) {
    for (text, at) in refused {
        let (got, got_at) = error_of(text, goal).unwrap_or_else(|| panic!("{text} parses"));
        assert!(got.starts_with(message), "{text}: {got}");
        assert_eq!(got_at, *at, "{text}: {got}");
    }
    for text in allowed {
        assert_eq!(error_of(text, goal), None, "{text}");
    }
}

const SCRIPT: Goal = Goal::Script;
const MODULE: Goal = Goal::Module;
const REDEFINITION: &str = "invalid redefinition of lexical identifier";

#[test]
fn a_let_redeclaring_a_var_is_an_error() {
    rule(
        SCRIPT,
        REDEFINITION,
        &[
            ("var x; let x;", "x"),
            ("{ var x; } let x;", "x"),
            ("function f() { { var x; } const x = 1; }", "x"),
            ("{ { var x; } class x {} }", "x"),
        ],
        &[
            "var x; { let x; }",
            "{ let x; } var x;",
            "function f() { var x; } let x;",
        ],
    );
}

#[test]
fn a_var_redeclaring_a_lexical_binding_is_an_error() {
    rule(
        SCRIPT,
        REDEFINITION,
        &[
            ("let x; var x;", "x"),
            ("let x; { var x; }", "x"),
            ("for (let x;;) { var x; }", "x"),
            ("switch (0) { case 1: let x; default: var x; }", "x"),
            ("{ function x() {} var x; }", "x"),
        ],
        &[
            "let x; function f() { var x; }",
            "var x; var x;",
            "function x() {} var x;",
        ],
    );
}

#[test]
fn a_lexical_binding_declared_twice_is_an_error() {
    rule(
        SCRIPT,
        REDEFINITION,
        &[
            ("let x; let x;", "x"),
            ("const x = 1; class x {}", "x"),
            ("let x; function x() {}", "x"),
            ("{ function* x() {} function x() {} }", "x"),
            ("'use strict'; { function x() {} function x() {} }", "x"),
        ],
        &[
            "{ function x() {} function x() {} }",
            "let x; { let x; }",
            "function x() {} function x() {}",
        ],
    );
}

#[test]
fn a_module_s_functions_are_lexical() {
    rule(
        MODULE,
        REDEFINITION,
        &[
            ("function x() {} function x() {}", "x"),
            ("var x; function x() {}", "x"),
            ("import x from 'm'; var x;", "x"),
            ("import { x } from 'm'; import { y as x } from 'n';", "x"),
        ],
        &["function x() {} { function x() {} }"],
    );
}

#[test]
fn a_lexical_binding_named_as_a_parameter_is_an_error() {
    rule(
        SCRIPT,
        REDEFINITION,
        &[
            ("function f(a) { let a; }", "a"),
            ("function f(a = 1) { const a = 2; }", "a"),
            ("(a) => { class a {} }", "a"),
            ("({ m(a) { let a; } });", "a"),
        ],
        &[
            "function f(a) { var a; }",
            "function f(a) { { let a; } }",
            "function a() { let a; }",
        ],
    );
}

#[test]
fn a_catch_parameter_redeclared_in_its_block_is_an_error_but_for_a_var_of_a_name() {
    rule(
        SCRIPT,
        REDEFINITION,
        &[
            ("try {} catch (e) { let e; }", "e"),
            ("try {} catch ([e]) { var e; }", "e"),
            ("try {} catch ({ e }) { for (var e of []); }", "e"),
        ],
        &[
            "try {} catch (e) { var e; }",
            "try {} catch (e) { for (var e of []); }",
            "try {} catch (e) { { let e; } }",
        ],
    );
}

#[test]
fn a_private_name_no_class_declares_is_an_error() {
    rule(
        SCRIPT,
        "undefined private field",
        &[
            ("class C { m() { this.#x; } }", "#x"),
            ("class C { #y; m() { class D { n() { this.#x; } } } }", "#x"),
            ("this.#x;", "#x"),
        ],
        &[
            "class C { #x; m() { class D { n(o) { o.#x; } } } }",
            "class C { m() { this.#x; } #x; }",
        ],
    );
}

#[test]
fn a_duplicate_private_name_is_an_error() {
    rule(
        SCRIPT,
        "duplicate private name",
        &[
            ("class C { #x; #x; }", "#x"),
            ("class C { #x; #x() {} }", "#x"),
            ("class C { get #x() {} static set #x(v) {} }", "#x"),
            ("class C { get #x() {} get #x() {} }", "#x"),
        ],
        &["class C { #x; m() { class D { #x; } } }"],
    );
}

#[test]
fn a_getter_and_setter_pair_of_a_private_name_is_allowed() {
    rule(
        SCRIPT,
        "duplicate private name",
        &[],
        &[
            "class C { get #x() {} set #x(v) {} }",
            "class C { static set #x(v) {} static get #x() {} }",
        ],
    );
}

#[test]
fn an_export_of_an_undeclared_name_is_an_error() {
    rule(
        MODULE,
        "export 'x' is not defined",
        &[
            ("export { x };", "x"),
            ("{ var y; let x; } export { x };", "x"),
        ],
        &[
            "export { x }; var x;",
            "export { x } from 'm';",
            "import { x } from 'm'; export { x };",
        ],
    );
}

#[test]
fn a_duplicate_export_is_an_error() {
    rule(
        MODULE,
        "duplicate exported name",
        &[
            ("var x; export { x, x };", "x"),
            ("var x; export { x as 'y', x as y };", "y"),
            ("export default 1; export default 2;", "export default 2;"),
            ("export var a; export * as a from 'm';", "a"),
        ],
        &[
            "var x; export { x, x as y };",
            "export * from 'm'; export * from 'n';",
        ],
    );
}

#[test]
fn break_to_an_undefined_label_is_an_error() {
    rule(
        SCRIPT,
        "undefined label",
        &[
            ("while (0) break l;", "l"),
            ("l: { function f() { break l; } }", "l"),
        ],
        &["l: while (0) break l;", "l: { break l; }"],
    );
}

#[test]
fn a_duplicate_label_is_an_error() {
    rule(
        SCRIPT,
        "duplicate label",
        &[("l: l: ;", "l"), ("l: { l: ; }", "l")],
        &["l: ; l: ;", "l: { m: ; }"],
    );
}

#[test]
fn continue_to_a_label_of_no_loop_is_an_error() {
    rule(
        SCRIPT,
        "continue must target a loop",
        &[("l: { while (0) continue l; }", "l")],
        &["l: m: while (0) continue l;", "l: for (;;) continue l;"],
    );
}

#[test]
fn break_and_continue_outside_what_they_end_are_errors() {
    for text in [
        "break;",
        "continue;",
        "while (0) { function f() { break; } }",
        "switch (0) { case 0: continue; }",
        "l: { break; }",
        "l: if (1) break;",
    ] {
        assert!(error_of(text, SCRIPT).is_some(), "{text}");
    }
    for text in [
        "while (0) break;",
        "switch (0) { case 0: break; }",
        "do continue; while (0);",
        "l: { break l; }",
        "l: while (0) { break; }",
    ] {
        assert_eq!(error_of(text, SCRIPT), None, "{text}");
    }
}

#[test]
fn the_assignment_to_a_call_is_an_error_in_strict_code_only() {
    for text in [
        "f() = 1;",
        "f() += 1;",
        "f()++;",
        "--f();",
        "for (f() in o);",
        "for (f() of o);",
    ] {
        assert_eq!(error_of(text, SCRIPT), None, "{text}");
        let strict = format!("'use strict'; {text}");
        let (message, _) = error_of(&strict, SCRIPT).unwrap_or_else(|| panic!("{strict} parses"));
        assert!(message.starts_with("invalid"), "{strict}: {message}");
    }
}

#[test]
fn logical_assignment_to_a_call_is_an_error_everywhere() {
    for text in [
        "f() &&= 1;",
        "f() ||= 1;",
        "f() ??= 1;",
        "[f()] = [];",
        "({ a: f() } = {});",
    ] {
        assert!(error_of(text, SCRIPT).is_some(), "{text}");
    }
}

#[test]
fn a_message_shows_at_most_64_characters_of_a_word() {
    let long = "x".repeat(100);
    let (message, _) = error_of(&format!("let {long}; let {long};"), SCRIPT).unwrap();
    assert_eq!(message, format!("{REDEFINITION} '{}'", "x".repeat(64)));
    let (message, _) = error_of(&format!("break {long};"), SCRIPT).unwrap();
    assert_eq!(message, format!("undefined label '{}'", "x".repeat(64)));
}
