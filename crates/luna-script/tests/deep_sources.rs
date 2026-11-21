//! Hostile sources nested far deeper than the engine compiles, written to defeat a scan of
//! brackets, or after something the engine refuses: each is refused or compiles, and no
//! parser recurses past the stack. Each case runs in a child process, so a stack overflow
//! fails the test instead of ending the run.

mod common;

use common::*;
use serde_json::json;

/// How deep each probe nests.
const N: usize = 100_000;

/// Leading syntax errors that the parser can report before reaching the deep expression.
const BEFORE: [&str; 4] = [
    "let a; let a;\n",
    "'use strict'; 010;\n",
    "function f(a, a) { 'use strict' }\n",
    "a: a: ;\n",
];

/// An expression 100,000 parentheses deep.
fn deep() -> String {
    format!("{}1{}", "(".repeat(N), ")".repeat(N))
}

/// Code that nests 100,000 deep in ways a scan of brackets misses: TypeScript's generics,
/// type assertions, `keyof` and return types, a reserved word as a property name before a
/// `/`, and `return` and a line break before a regular expression of closing brackets.
fn probes() -> Vec<String> {
    vec![
        format!("let x: {}B{} = 1;", "A<".repeat(N), ">".repeat(N)),
        format!("let x = {}1;", "<A>".repeat(N)),
        format!("let x: {}A;", "keyof ".repeat(N)),
        format!("let a = {{}}; a.if / {} / 1;", deep()),
        format!(
            "function f() {{ return\n/[)))]/; }} {}",
            "[".repeat(N) + &"]".repeat(N)
        ),
        format!("let f = {}0;", "(): void => ".repeat(N)),
    ]
    .into_iter()
    .chain(BEFORE.iter().map(|b| format!("{b}let x = {};", deep())))
    .collect()
}

/// Runs `test` of this file in a child process; whether it passed, and what it printed.
fn in_child(test: &str) -> (bool, String) {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env("LUNA_TEST_CHILD", "1")
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

/// Runs `work` on a thread of 8 MiB, as a main thread has, in the child only.
fn on_a_main_thread(work: impl FnOnce() + Send + 'static) {
    if std::env::var_os("LUNA_TEST_CHILD").is_none() {
        return;
    }
    let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(work);
    thread.unwrap().join().unwrap();
}

#[test]
fn hostile_sources_in_a_child() {
    on_a_main_thread(|| {
        for probe in probes() {
            let mut app = sandboxed_app();
            enable_eval(&mut app);
            let module = format!("{probe}\nexport function load() {{}}\n");
            let js = script(&mut app, "t.deep", "", &module);
            println!("module: {:?}", js.map_err(|e| e.to_string()));
            let mut app = sandboxed_app();
            let ts = ts(&mut app, "t.deep", "", &module);
            println!("module: {:?}", ts.map_err(|e| e.to_string()));
            let mut app = sandboxed_app();
            enable_eval(&mut app);
            let r = app.invoke("script.eval", json!({ "code": probe }));
            println!("eval: {:?}", r.map_err(|e| e.to_string()));
        }
    });
}

#[test]
fn hostile_sources_are_refused_and_never_overflow() {
    let (passed, text) = in_child("hostile_sources_in_a_child");
    assert!(passed, "{text}");
    let n = probes().len();
    assert_eq!(text.matches("module: Err").count(), 2 * n, "{text}");
    assert_eq!(text.matches("eval: Err").count(), n, "{text}");
}
