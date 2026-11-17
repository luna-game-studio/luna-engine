//! The front names a script module's functions, and a module has one fingerprint: what
//! `luna.script` links a module library by.

use luna_tsc::front::{Function, functions};
use luna_tsc::{Contract, fingerprint};

const MAIN: &str = r#"import { api, capability, component, singleton, system, u32 } from "luna";
import { half } from "./util";

export const Counter = component("t.front::Counter", { value: u32 });
const LIMIT = 100;

export function load() {
  const input = singleton("t.front");
  system({
    name: "t.front.step",
    query: { write: [Counter] },
    run(chunk) {
      const c = chunk.write(Counter);
      for (let i = 0; i < chunk.len; i++) c.setValue(i, next(c.value(i)));
    },
  });
  capability({ id: "t_front.get", effects: "read_only" }, (cx) => ({ v: half(LIMIT), input }));
  api.provide("t.front.v1", {
    value(cx, input) { return { value: clamp(input.value) }; },
  });
  function local(x) { return x + 1; }
  local(1);
}

function next(v) {
  return clamp(v + 1);
}

const clamp = (v) => (v > LIMIT ? LIMIT : v);
"#;

const UTIL: &str = r#"export function half(x) {
  return x / 2;
}
"#;

/// The module's functions, `main.ts` importing `./util` (`util.ts`).
fn front(main: &str) -> Vec<Function> {
    functions(&[("main.js", main), ("util.ts", UTIL)]).unwrap()
}

#[test]
fn keys_name_callbacks_by_their_system_capability_or_entry_and_helpers_by_name() {
    let keys: Vec<String> = front(MAIN).into_iter().map(|f| f.key).collect();
    assert_eq!(
        keys,
        [
            "main.js#load",
            "main.js#load/system[t.front.step].run",
            "main.js#load/capability[t_front.get]",
            "main.js#load/api[t.front.v1].value",
            "main.js#load/local",
            "main.js#next",
            "main.js#clamp",
            "util.ts#half",
        ]
    );
}

#[test]
fn a_module_s_fingerprint_is_of_its_name_every_byte_of_its_files_and_the_contracts_it_is_typed_against()
 {
    let name = "t.front";
    let files = [("main.js", MAIN), ("util.ts", UTIL)];
    let of = fingerprint(name, &files, &[]);
    assert_eq!(of, fingerprint(name, &files, &[]));
    // The order the files are read in is not the module.
    assert_eq!(of, fingerprint(name, &[files[1], files[0]], &[]));
    let commented = MAIN.replace("const LIMIT = 100;", "const LIMIT = 100; // the most");
    let spaced = UTIL.replace("x / 2", "x  / 2");
    let contract = |value: &str| Contract {
        module: "t.other".into(),
        components: vec![("Other".into(), serde_json::json!({ "name": value }))],
        ..Contract::default()
    };
    let others = [
        fingerprint("t.other", &files, &[]),
        // A comment, a space in another file, a byte moved from one file to the next.
        fingerprint(name, &[("main.js", &commented), files[1]], &[]),
        fingerprint(name, &[files[0], ("util.ts", &spaced)], &[]),
        fingerprint(
            name,
            &[
                ("main.js", &MAIN[..MAIN.len() - 1]),
                ("util.ts", &format!("\n{UTIL}")),
            ],
            &[],
        ),
        // A file more, a file less, a file under another path.
        fingerprint(name, &[files[0], files[1], ("more.ts", "")], &[]),
        fingerprint(name, &files[..1], &[]),
        fingerprint(name, &[files[0], ("lib/util.ts", UTIL)], &[]),
        // What the module is typed against from outside its files.
        fingerprint(name, &files, &[contract("t.other::Other")]),
        fingerprint(name, &files, &[contract("t.other::Another")]),
    ];
    let mut all = others.to_vec();
    all.push(of);
    all.sort();
    all.dedup();
    assert_eq!(all.len(), others.len() + 1, "{others:?} and {of}");
}

#[test]
fn a_module_s_fingerprint_changes_with_the_compiler_that_types_it() {
    let files = [("main.js", MAIN), ("util.ts", UTIL)];
    let of = fingerprint("t.front", &files, &[]);
    // What the compiler emits is set by its sources, not by its crate's version.
    assert_ne!(luna_tsc::COMPILER, env!("CARGO_PKG_VERSION"));
    let another = luna_tsc::testing::with_compiler("another compiler", || {
        fingerprint("t.front", &files, &[])
    });
    assert_ne!(of, another);
    assert_eq!(of, fingerprint("t.front", &files, &[]));
}

#[test]
fn the_compiler_s_part_of_a_fingerprint_takes_the_runtime_its_code_calls() {
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let crates = workspace.join("crates");
    let lock = std::fs::read_to_string(workspace.join("Cargo.lock")).unwrap();
    assert_eq!(
        luna_tsc::COMPILER,
        luna_tsc::testing::compiler_hash(&crates, &lock)
    );
    // A copy of the sources it reads, with a change to the runtime's source alone.
    let copy = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("compiler-crates");
    let _ = std::fs::remove_dir_all(&copy);
    for dir in [
        "luna-tsc/src",
        "luna-script-rt/src",
        "luna-abi/src",
        "luna-format/src",
        "luna-js/src/syntax",
    ] {
        copy_dir(&crates.join(dir), &copy.join(dir));
    }
    assert_eq!(
        luna_tsc::testing::compiler_hash(&copy, &lock),
        luna_tsc::COMPILER
    );
    let call = copy.join("luna-script-rt/src/lib.rs");
    let text = std::fs::read_to_string(&call).unwrap() + "\n// another runtime\n";
    std::fs::write(&call, text).unwrap();
    assert_ne!(
        luna_tsc::testing::compiler_hash(&copy, &lock),
        luna_tsc::COMPILER
    );
    // And the parser it reads scripts with: luna-js's own.
    let parser = crates.join("luna-js/src/syntax");
    copy_dir(&parser, &copy.join("luna-js/src/syntax"));
    std::fs::copy(
        crates.join("luna-script-rt/src/lib.rs"),
        copy.join("luna-script-rt/src/lib.rs"),
    )
    .unwrap();
    assert_eq!(
        luna_tsc::testing::compiler_hash(&copy, &lock),
        luna_tsc::COMPILER
    );
    let lexer = copy.join("luna-js/src/syntax/lexer.rs");
    let text = std::fs::read_to_string(&lexer).unwrap() + "\n// another parser\n";
    std::fs::write(&lexer, text).unwrap();
    assert_ne!(
        luna_tsc::testing::compiler_hash(&copy, &lock),
        luna_tsc::COMPILER
    );
    // And the version of `syn`, which reads a module crate's Rust part.
    let older = lock.replacen(
        "name = \"syn\"\nversion = \"",
        "name = \"syn\"\nversion = \"0.",
        1,
    );
    assert_ne!(
        luna_tsc::testing::compiler_hash(&crates, &older),
        luna_tsc::COMPILER
    );
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for item in std::fs::read_dir(from).unwrap().flatten() {
        let path = item.path();
        match path.is_dir() {
            true => copy_dir(&path, &to.join(item.file_name())),
            false => drop(std::fs::copy(&path, to.join(item.file_name())).unwrap()),
        }
    }
}
