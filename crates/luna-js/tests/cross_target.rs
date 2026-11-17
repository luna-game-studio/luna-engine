//! The limits count the same natively and as wasm32 under Node: fuel, the depth of a
//! recursion, the accounted size and the cycle passes, where memory runs out, and what
//! generators and the job queue count; and the tests of a value's layout pass on wasm32's
//! 32-bit pointers. In wasm32 `Atomics.wait` throws, since no runtime there blocks. Skipped when Node or the wasm32 target is missing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[path = "cross_target/programs.rs"]
mod programs;

const WASM_TARGET: &str = "wasm32-unknown-unknown";

/// Instantiates the module, calls the export named (with the bytes of the file `input` copied
/// into the module's memory, when one is given), and prints its counts, one a line.
const NODE_RUNNER: &str = r#"
const [file, name, input] = process.argv.slice(1);
const fs = require('fs');
WebAssembly.instantiate(fs.readFileSync(file), {}).then(({ instance }) => {
  const e = instance.exports;
  let ptr;
  if (input) {
    const bytes = fs.readFileSync(input);
    const at = e.alloc(bytes.length);
    new Uint8Array(e.memory.buffer, at, bytes.length).set(bytes);
    ptr = e[name](at, bytes.length);
  } else {
    ptr = e[name]();
  }
  const length = Number(new BigUint64Array(e.memory.buffer, ptr, 1)[0]);
  const counts = new BigUint64Array(e.memory.buffer, ptr + 8, length);
  console.log(Array.from(counts, c => c.toString()).join('\n'));
});
"#;

/// Runs `cargo` with `args` for wasm32 in a target directory of its own, with Intl and its
/// compiled data when this test has it, so the two realms are the same; returns that
/// directory and what cargo wrote on its error output; `None` when Node or the target is
/// missing.
fn for_wasm32(args: &[&str]) -> Option<(PathBuf, String)> {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: node is not installed");
        return None;
    }
    let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("limits-wasm");
    let out = Command::new(env!("CARGO"))
        .args(args)
        .args(match cfg!(feature = "intl") {
            // Every locale's compiled data, as natively, where a web build reads a blob.
            true => ["--features", "intl-compiled-data"].as_slice(),
            false => ["--no-default-features"].as_slice(),
        })
        .args(["-p", "luna-js", "--target", WASM_TARGET, "--target-dir"])
        .arg(&target_dir)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if !out.status.success() {
        if stderr.contains("target may not be installed") {
            eprintln!("skipped: the {WASM_TARGET} target is not installed");
            return None;
        }
        panic!("building for wasm32 failed:\n{stderr}");
    }
    Some((target_dir, stderr))
}

/// The probe built for wasm32, once; `None` when Node or the target is missing.
fn module() -> Option<&'static Path> {
    static MODULE: OnceLock<Option<PathBuf>> = OnceLock::new();
    MODULE
        .get_or_init(|| {
            let args = ["build", "--release", "--example", "limits_probe"];
            let (target_dir, _) = for_wasm32(&args)?;
            Some(
                target_dir
                    .join(WASM_TARGET)
                    .join("release/examples/limits_probe.wasm"),
            )
        })
        .as_deref()
}

/// What the export `name` of the wasm32 module counts.
fn in_wasm32(module: &Path, name: &str) -> Vec<u64> {
    in_wasm32_with(module, name, None)
}

/// What the export `name` of the wasm32 module counts, given the bytes of the file `input`.
fn in_wasm32_with(module: &Path, name: &str, input: Option<&Path>) -> Vec<u64> {
    let out = Command::new("node")
        .args(["-e", NODE_RUNNER, "--"])
        .arg(module)
        .arg(name)
        .args(input)
        .output()
        .expect("node runs");
    assert!(
        out.status.success(),
        "the wasm32 module failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| line.parse().unwrap())
        .collect()
}

#[test]
fn fuel_used_is_the_same_natively_and_in_wasm32() {
    let Some(module) = module() else { return };
    assert_eq!(in_wasm32(module, "fuel_used"), programs::fuel_used());
}

#[test]
#[cfg(feature = "intl-export")]
fn the_same_intl_blob_uses_the_same_fuel_natively_and_in_wasm32() {
    let Some(module) = module() else { return };
    let blob = luna_js::intl::export_blob(&["zh-CN".to_string()]).unwrap();
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cross-target-intl.postcard");
    std::fs::write(&file, &blob).unwrap();
    let native = programs::blob_fuel_used(&blob);
    assert!(native[1] > 1000, "the program formats: {native:?}");
    assert_eq!(
        in_wasm32_with(module, "blob_fuel_used", Some(&file)),
        native
    );
}

#[test]
fn a_recursion_overflows_at_the_same_depth_natively_and_in_wasm32() {
    let Some(module) = module() else { return };
    assert_eq!(
        in_wasm32(module, "recursion_depths"),
        programs::recursion_depths()
    );
}

#[test]
fn accounted_size_and_cycle_passes_are_the_same_natively_and_in_wasm32() {
    let Some(module) = module() else { return };
    assert_eq!(
        in_wasm32(module, "accounted_and_passes"),
        programs::accounted_and_passes()
    );
}

#[test]
fn out_of_memory_happens_at_the_same_allocation_natively_and_in_wasm32() {
    let Some(module) = module() else { return };
    assert_eq!(
        in_wasm32(module, "out_of_memory"),
        programs::out_of_memory()
    );
}

#[test]
fn generators_count_the_same_natively_and_in_wasm32() {
    let Some(module) = module() else { return };
    assert_eq!(in_wasm32(module, "generators"), programs::generators());
}

#[test]
fn the_job_queue_counts_the_same_natively_and_in_wasm32() {
    let Some(module) = module() else { return };
    assert_eq!(in_wasm32(module, "jobs"), programs::jobs());
}

#[test]
fn in_wasm32_atomics_wait_throws_and_there_are_no_agents() {
    // Natively the wait finds 0, not 1, and returns without blocking.
    assert_eq!(programs::shared_memory(), [0, 0, 475]);
    let Some(module) = module() else { return };
    assert_eq!(in_wasm32(module, "shared_memory"), [1, 0, 475]);
}

#[test]
fn the_web_module_s_stack_holds_the_native_stack_luna_js_needs() {
    use luna_js::limits::{MAX_REENTRIES, NATIVE_STACK};
    let native = programs::stack();
    assert_eq!(native[1..], [u64::from(MAX_REENTRIES), 1, 1]);
    let Some(module) = module() else { return };
    // The probe's stack is the one a web module that runs luna-js links with, from
    // `NATIVE_STACK`; wasm32's stack starts at its size and grows down.
    let wasm = in_wasm32(module, "stack");
    let size = NATIVE_STACK as u64;
    assert!(
        wasm[0] <= size && wasm[0] > size - (64 << 10),
        "{} of {size}",
        wasm[0]
    );
    assert_eq!(wasm[1..], native[1..]);
}

#[test]
#[ignore = "prints the Rust stack a re-entry takes in wasm32"]
fn the_rust_stack_of_a_re_entry_in_wasm32() {
    let Some(module) = module() else { return };
    let bytes = in_wasm32(module, "reentry_stack");
    println!(
        "a re-entry takes {} bytes of wasm32's stack in linear memory, {} natively",
        bytes[0],
        programs::reentry_stack()
    );
}

#[test]
fn the_deepest_parse_fits_the_stack_in_wasm32() {
    let native = programs::syntax_stack();
    assert!(native.iter().all(|&bytes| bytes != u64::MAX), "{native:?}");
    let Some(module) = module() else { return };
    let parses = in_wasm32(module, "syntax_stack");
    let reentry = in_wasm32(module, "reentry_stack")[0];
    let deepest = parses.iter().copied().max().unwrap();
    assert!(
        deepest != u64::MAX,
        "a parse at the bound failed in wasm32: {parses:?}"
    );
    // wasm32's stack in linear memory is Rust's default for the target, 1 MiB.
    let room = (1u64 << 20) - u64::from(luna_js::limits::MAX_REENTRIES) * reentry;
    println!(
        "the deepest parse takes {deepest} bytes of wasm32's stack in linear memory ({} a unit), \
         {} natively; {room} are left beside the re-entries",
        deepest / u64::from(luna_js::syntax::MAX_DEPTH),
        native.iter().max().unwrap(),
    );
    assert!(deepest < room, "{deepest} bytes of {room}");
}

/// Calls `main` of a test binary built for wasm32 with no arguments: it returns once every
/// test passed, and a test that fails traps, wasm32 aborting on a panic.
const NODE_TESTS: &str = r#"
const file = process.argv[1];
const module = new WebAssembly.Module(require('fs').readFileSync(file));
new WebAssembly.Instance(module, {}).exports.main(0, 0);
"#;

#[test]
fn the_tests_of_a_value_s_layout_pass_in_wasm32() {
    let Some((_, built)) = for_wasm32(&["test", "--no-run", "--test", "values"]) else {
        return;
    };
    let tests = built
        .lines()
        .find_map(|line| line.trim().strip_prefix("Executable tests/values.rs ("))
        .and_then(|rest| rest.strip_suffix(')'))
        .expect("cargo names the test binary it built");
    let out = Command::new("node")
        .args(["-e", NODE_TESTS, "--"])
        .arg(tests)
        .output()
        .expect("node runs");
    assert!(
        out.status.success(),
        "a test of tests/values.rs failed in wasm32:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
