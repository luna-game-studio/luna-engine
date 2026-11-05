//! The golden-state scene stepped natively and as wasm32 under Node gives the same state after
//! every frame, bit for bit. Skipped when Node or the wasm32 target is missing.

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "golden/scene.rs"]
mod scene;

const FRAMES: u32 = 300;
const WASM_TARGET: &str = "wasm32-unknown-unknown";

/// Instantiates the module and prints one hex hash per line.
const NODE_RUNNER: &str = r#"
const [file, frames] = process.argv.slice(1);
WebAssembly.instantiate(require('fs').readFileSync(file), {}).then(({ instance }) => {
  const e = instance.exports;
  const ptr = e.golden_frame_hashes(Number(frames));
  const hashes = new BigUint64Array(e.memory.buffer, ptr, Number(frames));
  console.log(Array.from(hashes, h => h.toString(16)).join('\n'));
});
"#;

fn features() -> Vec<&'static str> {
    [
        ("double-precision", cfg!(feature = "double-precision")),
        (
            "cross-platform-deterministic",
            cfg!(feature = "cross-platform-deterministic"),
        ),
        ("object-layer-u32", cfg!(feature = "object-layer-u32")),
    ]
    .into_iter()
    .filter_map(|(name, on)| on.then_some(name))
    .collect()
}

/// Builds the golden-state module for wasm32 with this build's features; `None` when the target
/// is not installed.
fn build_wasm() -> Option<PathBuf> {
    let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("golden-wasm");
    let out = Command::new(env!("CARGO"))
        .args([
            "build",
            "--release",
            "-p",
            "luna-physics",
            "--example",
            "golden_state",
        ])
        .args(["--target", WASM_TARGET, "--no-default-features"])
        .arg(format!("--features={}", features().join(",")))
        .arg("--target-dir")
        .arg(&target_dir)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        if stderr.contains("target may not be installed") {
            return None;
        }
        panic!("building the wasm32 module failed:\n{stderr}");
    }
    Some(
        target_dir
            .join(WASM_TARGET)
            .join("release/examples/golden_state.wasm"),
    )
}

fn wasm_frame_hashes(module: &Path) -> Vec<u64> {
    let out = Command::new("node")
        .args(["-e", NODE_RUNNER, "--"])
        .arg(module)
        .arg(FRAMES.to_string())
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
        .map(|l| u64::from_str_radix(l, 16).unwrap())
        .collect()
}

#[test]
#[cfg_attr(
    not(feature = "cross-platform-deterministic"),
    ignore = "native and wasm32 only match with cross-platform-deterministic"
)]
fn native_and_wasm32_step_the_golden_scene_to_identical_states() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: node is not installed");
        return;
    }
    let Some(module) = build_wasm() else {
        eprintln!("skipped: the {WASM_TARGET} target is not installed");
        return;
    };
    let native = scene::frame_hashes(FRAMES);
    let wasm = wasm_frame_hashes(&module);
    assert_eq!(wasm.len(), native.len());
    let first_difference = native.iter().zip(&wasm).position(|(a, b)| a != b);
    assert_eq!(first_difference, None, "frames differ from this one on");
}
