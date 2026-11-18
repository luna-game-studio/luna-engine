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

/// Loads module `t.<name>` from `<name>.js` (and `<name>.js.map` when `map` is given) written
/// to a directory of its own, sandboxed with the cap: what `script.list` shows of it, and how
/// much the load grew the peak.
fn load_peak(name: &str, js: &str, map: Option<&str>) -> (serde_json::Value, u64) {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("memory-peak")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = format!("[module t.{name}]\nversion = \"0.1.0\"\nlimits.memory_mb = {CAP_MB}\n");
    std::fs::write(dir.join(format!("{name}.luna")), manifest).unwrap();
    std::fs::write(dir.join(format!("{name}.js")), js).unwrap();
    if let Some(map) = map {
        std::fs::write(dir.join(format!("{name}.js.map")), map).unwrap();
    }
    let mut app = sandboxed_app();
    let path = dir.join(format!("{name}.luna"));
    let path = path.to_str().unwrap();
    let (_, grown) = peak_growth(|| app.invoke("script.load", json!({ "path": path })));
    println!("t.{name} grew the peak by {} MiB", grown >> 20);
    (listed(&mut app, &format!("t.{name}")), grown)
}

/// `bytes` in standard base64, padded.
fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (k, &b)| n | u32::from(b) << (16 - 8 * k));
        for k in 0..4 {
            match k <= chunk.len() {
                true => out.push(DIGITS[(n >> (18 - 6 * k) & 63) as usize] as char),
                false => out.push('='),
            }
        }
    }
    out
}

/// The cap in bytes, as a test's sizes are.
const CAP: usize = (CAP_MB << 20) as usize;

#[test]
fn a_source_map_of_many_names_is_read_within_a_few_caps() {
    let _alone = alone();
    // 7 MB of names, within the cap as text: luna reads no names.
    let names = "0,".repeat(3_500_000) + "0";
    let map =
        format!(r#"{{"version":3,"sources":["main.ts"],"names":[{names}],"mappings":"AAAA"}}"#);
    let js = "export function load() {}\n//# sourceMappingURL=names.js.map\n";
    let (listed, grown) = load_peak("names", js, Some(&map));
    assert_eq!(listed["state"], "enabled", "{listed}");
    assert!(listed["source_map_error"].is_null(), "{listed}");
    assert!(grown < 8 * (CAP_MB << 20), "{} MiB", grown >> 20);
}

#[test]
fn a_source_map_of_more_sources_than_the_memory_holds_is_ignored() {
    let _alone = alone();
    // 7 MB of empty sources, within the cap as text, each a string once read.
    let sources = r#"" ","#.repeat(1_700_000) + r#""a""#;
    let map = format!(r#"{{"version":3,"sources":[{sources}],"mappings":"AAAA"}}"#);
    let js = "export function load() {}\n//# sourceMappingURL=sources.js.map\n";
    let (listed, grown) = load_peak("sources", js, Some(&map));
    assert_eq!(listed["state"], "enabled", "{listed}");
    let why = listed["source_map_error"].to_string();
    assert!(why.contains("memory"), "{why}");
    assert!(grown < 8 * (CAP_MB << 20), "{} MiB", grown >> 20);
}

#[test]
fn a_source_map_file_far_larger_than_the_memory_is_not_read() {
    let _alone = alone();
    let content = "x".repeat(100 << 20);
    let map = format!(
        r#"{{"version":3,"sources":["a.ts"],"sourcesContent":["{content}"],"mappings":"AAAA"}}"#
    );
    let js = "export function load() {}\n//# sourceMappingURL=bigfile.js.map\n";
    let (listed, grown) = load_peak("bigfile", js, Some(&map));
    assert_eq!(listed["state"], "enabled", "{listed}");
    let why = listed["source_map_error"].to_string();
    assert!(why.contains("memory"), "{why}");
    assert!(grown < 8 * (CAP_MB << 20), "{} MiB", grown >> 20);
}

#[test]
fn an_inline_source_map_past_what_its_file_leaves_of_the_memory_is_ignored() {
    let _alone = alone();
    // The file within the cap, its map's text within it too, but not both.
    let content = "x".repeat(CAP * 5 / 10);
    let map = format!(
        r#"{{"version":3,"sources":["a.ts"],"sourcesContent":["{content}"],"mappings":"AAAA"}}"#
    );
    let js = format!(
        "export function load() {{}}\n//# sourceMappingURL=data:application/json;base64,{}\n",
        base64(map.as_bytes())
    );
    assert!(js.len() < CAP && map.len() < CAP && js.len() + map.len() > CAP);
    let (listed, _) = load_peak("inline", &js, None);
    assert_eq!(listed["state"], "enabled", "{listed}");
    let why = listed["source_map_error"].to_string();
    assert!(why.contains("memory"), "{why}");
}

#[test]
fn a_script_file_larger_than_the_memory_is_refused_before_it_is_read() {
    let _alone = alone();
    let content = "x".repeat(60 << 20);
    let map = format!(
        r#"{{"version":3,"sources":["a.ts"],"sourcesContent":["{content}"],"mappings":"AAAA"}}"#
    );
    let js = format!(
        "export function load() {{}}\n//# sourceMappingURL=data:application/json;base64,{}\n",
        base64(map.as_bytes())
    );
    drop((content, map));
    let (listed, grown) = load_peak("bigjs", &js, None);
    assert_ne!(listed["state"], "enabled", "{listed}");
    let why = listed["error"].to_string();
    assert!(why.contains("memory"), "{why}");
    assert!(grown < 8 * (CAP_MB << 20), "{} MiB", grown >> 20);
}
