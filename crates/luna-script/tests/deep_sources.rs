//! Sources nested far deeper than the engine compiles, after something the engine refuses
//! or cannot read: each is refused before any parser recurses that deep. Each case runs in
//! a child process, so a stack overflow fails the test instead of ending the run.

mod common;

use common::*;
use serde_json::json;

/// What comes first, refused by `luna-js`'s parser for a reason of its own.
const BEFORE: [&str; 4] = [
    "let a; let a;\n",
    "'use strict'; 010;\n",
    "function f(a, a) { 'use strict' }\n",
    "a: a: ;\n",
];

/// An expression 100,000 parentheses deep.
fn deep() -> String {
    format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000))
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
fn deep_javascript_modules_in_a_child() {
    on_a_main_thread(|| {
        for before in BEFORE {
            let mut app = app();
            let source = format!("{before}export function load() {{ {}; }}\n", deep());
            let loaded = script(&mut app, "t.deep", "", &source);
            println!("module: {:?}", loaded.map_err(|e| e.to_string()));
        }
    });
}

#[test]
fn a_deep_javascript_module_after_an_error_is_refused() {
    let (passed, text) = in_child("deep_javascript_modules_in_a_child");
    assert!(passed, "{text}");
    assert_eq!(text.matches("module: Err").count(), BEFORE.len(), "{text}");
}

#[test]
fn deep_typescript_modules_in_a_child() {
    on_a_main_thread(|| {
        let mut app = app();
        let source = format!(
            "let a: number = 1;\nexport function load() {{ {}; }}\n",
            deep()
        );
        let loaded = ts(&mut app, "t.deep", "", &source);
        println!("module: {:?}", loaded.map_err(|e| e.to_string()));
    });
}

#[test]
fn a_deep_typescript_module_is_refused() {
    let (passed, text) = in_child("deep_typescript_modules_in_a_child");
    assert!(passed, "{text}");
    assert!(text.contains("module: Err"), "{text}");
}

#[test]
fn deep_evals_in_a_child() {
    on_a_main_thread(|| {
        let mut app = sandboxed_app();
        enable_eval(&mut app);
        for lang in ["ts", "js"] {
            for before in BEFORE.iter().chain(&["let a: number = 1;\n"]) {
                let code = format!("{before}return {};", deep());
                let r = app.invoke("script.eval", json!({ "code": code, "lang": lang }));
                println!("eval: {:?}", r.map_err(|e| e.to_string()));
            }
        }
    });
}

#[test]
fn a_deep_eval_is_refused() {
    let (passed, text) = in_child("deep_evals_in_a_child");
    assert!(passed, "{text}");
    assert_eq!(
        text.matches("eval: Err").count(),
        2 * (BEFORE.len() + 1),
        "{text}"
    );
}
