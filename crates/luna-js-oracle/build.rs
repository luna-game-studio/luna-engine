//! Compiles official QuickJS from the source cache, with the C of `src/shim.c` that runs
//! one program on it. Where the cache has no QuickJS, or the target is not a native one,
//! nothing is compiled and the crate's `run` says what is missing.

use std::path::{Path, PathBuf};

#[path = "src/sources.rs"]
mod sources;

/// The commit the checkout at `quickjs` is at: what its `HEAD` names.
fn commit(quickjs: &Path) -> String {
    let git = quickjs.join(".git");
    let head = std::fs::read_to_string(git.join("HEAD")).unwrap_or_default();
    match head.trim().strip_prefix("ref: ") {
        Some(branch) => std::fs::read_to_string(git.join(branch)).unwrap_or_default(),
        None => head,
    }
    .trim()
    .to_string()
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(quickjs)");
    println!("cargo::rerun-if-env-changed=LUNA_JS_SOURCES");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=src/shim.c");
    println!("cargo::rerun-if-changed=src/sources.rs");
    let named = std::env::var_os("LUNA_JS_SOURCES").map(PathBuf::from);
    let native = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch != "wasm32");
    let quickjs = match sources::sources_in(named) {
        Ok(quickjs) if native => quickjs,
        _ => {
            println!("cargo::rustc-env=LUNA_JS_ORACLE_COMMIT=");
            return;
        }
    };
    println!(
        "cargo::rerun-if-changed={}",
        quickjs.join(".git/HEAD").display()
    );
    println!(
        "cargo::rustc-env=LUNA_JS_ORACLE_COMMIT={}",
        commit(&quickjs)
    );
    println!("cargo::rustc-cfg=quickjs");

    let version = std::fs::read_to_string(quickjs.join("VERSION")).expect("QuickJS's VERSION");
    let mut build = cc::Build::new();
    // Intl and Temporal are one switch of QuickJS's build: both are compiled, and the
    // program run sees Intl only.
    build
        .opt_level(2)
        .warnings(false)
        .flag("-fwrapv")
        .define("_GNU_SOURCE", None)
        .define("CONFIG_VERSION", format!("\"{}\"", version.trim()).as_str())
        .define("CONFIG_TEMPORAL_INTL", None)
        .include(&quickjs)
        .file("src/shim.c");
    let top = [
        "quickjs.c",
        "libregexp.c",
        "libunicode.c",
        "dtoa.c",
        "cutils.c",
    ];
    build.files(top.iter().map(|file| quickjs.join(file)));
    for directory in ["intl", "temporal"] {
        let files = std::fs::read_dir(quickjs.join(directory)).expect("QuickJS's Intl");
        let mut files: Vec<PathBuf> = files
            .map(|file| file.expect("a source file").path())
            .filter(|file| file.extension().is_some_and(|c| c == "c"))
            .collect();
        files.sort();
        build.files(files);
    }
    build.compile("luna_js_oracle_quickjs");
    println!("cargo::rustc-link-lib=m");
    println!("cargo::rustc-link-lib=pthread");
}
