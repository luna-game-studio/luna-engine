//! The limits count the same natively and as wasm32 under Node: fuel, the depth of a
//! recursion, the accounted size and the cycle passes, where memory runs out, and what
//! generators and the job queue count. Skipped when Node or the wasm32 target is missing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[path = "cross_target/programs.rs"]
mod programs;

const WASM_TARGET: &str = "wasm32-unknown-unknown";

/// Instantiates the module, calls the export named, and prints its counts, one a line.
const NODE_RUNNER: &str = r#"
const [file, name] = process.argv.slice(1);
WebAssembly.instantiate(require('fs').readFileSync(file), {}).then(({ instance }) => {
  const e = instance.exports;
  const ptr = e[name]();
  const length = Number(new BigUint64Array(e.memory.buffer, ptr, 1)[0]);
  const counts = new BigUint64Array(e.memory.buffer, ptr + 8, length);
  console.log(Array.from(counts, c => c.toString()).join('\n'));
});
"#;

/// The probe built for wasm32, once; `None` when Node or the target is missing.
fn module() -> Option<&'static Path> {
    static MODULE: OnceLock<Option<PathBuf>> = OnceLock::new();
    MODULE
        .get_or_init(|| {
            if Command::new("node").arg("--version").output().is_err() {
                eprintln!("skipped: node is not installed");
                return None;
            }
            let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("limits-wasm");
            let out = Command::new(env!("CARGO"))
                .args([
                    "build",
                    "--release",
                    "-p",
                    "luna-js",
                    "--example",
                    "limits_probe",
                ])
                .args(["--target", WASM_TARGET, "--target-dir"])
                .arg(&target_dir)
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .output()
                .expect("cargo runs");
            let stderr = String::from_utf8_lossy(&out.stderr);
            if !out.status.success() {
                if stderr.contains("target may not be installed") {
                    eprintln!("skipped: the {WASM_TARGET} target is not installed");
                    return None;
                }
                panic!("building the wasm32 module failed:\n{stderr}");
            }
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
    let out = Command::new("node")
        .args(["-e", NODE_RUNNER, "--"])
        .arg(module)
        .arg(name)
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
