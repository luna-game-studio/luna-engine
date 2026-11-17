//! What a sandboxed script reads before its code runs stays within its memory cap: the
//! process's peak resident memory grows by a small multiple of the cap at most. Linux only,
//! and alone in its binary, its tests one at a time, as the peak is the process's.

#![cfg(target_os = "linux")]

mod common;

use std::sync::{Mutex, MutexGuard};

use common::*;
use serde_json::json;

/// Held by each test, so that no other runs while it measures the peak.
static ALONE: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A field of `/proc/self/status`, in KiB.
fn status(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with(field)).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

unsafe extern "C" {
    /// glibc's: gives the memory freed back to the system.
    fn malloc_trim(pad: usize) -> i32;
}

/// How much `work` grows the process's peak resident memory, in bytes.
fn peak_growth<T>(work: impl FnOnce() -> T) -> (T, u64) {
    // SAFETY: glibc's malloc_trim takes any size and only releases free memory.
    unsafe { malloc_trim(0) };
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    let before = status("VmHWM:").max(status("VmRSS:"));
    let out = work();
    (out, status("VmHWM:").saturating_sub(before) << 10)
}

/// The cap both tests give the script, in MiB.
const CAP_MB: u64 = 8;

#[test]
fn an_eval_larger_than_its_memory_is_refused_within_a_few_caps() {
    let _alone = alone();
    let mut app = eval_app();
    // 8 MiB of arrow functions, which take far more than 8 MiB to parse.
    let code = "(() => 0);".repeat((CAP_MB << 20) as usize / 10);
    let (ran, grown) =
        peak_growth(|| app.invoke("script.eval", json!({ "code": code, "memory_mb": CAP_MB })));
    assert!(ran.is_err(), "{ran:?}");
    println!("the eval grew the peak by {} MiB", grown >> 20);
    // Measured before the eval's parse had a budget: 285 MiB.
    assert!(grown < 8 * (CAP_MB << 20), "{} MiB", grown >> 20);
}

#[test]
fn a_tool_s_source_map_larger_than_the_memory_is_ignored_within_a_few_caps() {
    let _alone = alone();
    let mut app = sandboxed_app();
    let manifest = format!("[module t.bigmap]\nversion = \"0.1.0\"\nlimits.memory_mb = {CAP_MB}\n");
    let js = "export function load() {}\n//# sourceMappingURL=main.js.map\n";
    // 7 MB of one-field segments: within the cap as text, each a token once read, far past
    // it as tokens.
    let mappings = "A,".repeat(3_500_000);
    let map = format!(r#"{{"version":3,"sources":["main.ts"],"mappings":"{mappings}"}}"#);
    let files = [("main.js", js), ("main.js.map", map.as_str())];
    let (loaded, grown) =
        peak_growth(|| luna_script::load_files(&mut app, &manifest, "main.js", files));
    loaded.unwrap();
    println!("the map grew the peak by {} MiB", grown >> 20);
    let why = listed(&mut app, "t.bigmap")["source_map_error"].to_string();
    assert!(why.contains("memory"), "{why}");
    // Measured before the map was read within the cap: 536 MiB for 38 MiB of text.
    assert!(grown < 8 * (CAP_MB << 20), "{} MiB", grown >> 20);
}
