//! The web module links no TOML or Markdown parser: packs carry the model as JSON there.

use std::process::Command;

#[test]
fn the_wasm32_build_links_no_toml_crate() {
    // `luna-demo` is the web module; `luna-scene` reads entity files natively.
    for package in ["luna-data", "luna-scene", "luna-demo"] {
        let out = Command::new(env!("CARGO"))
            .args(["tree", "-p", package, "--target", "wasm32-unknown-unknown"])
            .args(["-e", "normal", "--prefix", "none", "--format", "{p}"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let graph = String::from_utf8(out.stdout).unwrap();
        let crates: Vec<&str> = graph.lines().filter_map(|l| l.split(' ').next()).collect();
        assert!(
            crates.contains(&"serde_json"),
            "the graph lists the crates: {graph}"
        );
        for parser in ["toml", "toml_edit", "toml_parser", "pulldown-cmark"] {
            assert!(
                !crates.contains(&parser),
                "{parser} is in the web graph of {package}:\n{graph}"
            );
        }
    }
}
