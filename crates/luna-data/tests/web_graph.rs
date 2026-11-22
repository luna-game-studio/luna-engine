//! The web module links no TOML or Markdown parser: packs carry the model as JSON there.

use std::process::Command;

#[test]
fn the_wasm32_build_links_no_toml_crate() {
    // `fps-and-replay` is the web module; `luna-scene` reads entity files natively.
    for package in ["luna-data", "luna-scene", "fps-and-replay"] {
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

/// The crates `package`'s build for `target` links (its normal dependencies).
fn graph(package: &str, target: &str) -> Vec<String> {
    let out = Command::new(env!("CARGO"))
        .args(["tree", "-p", package, "--target", target])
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
    graph
        .lines()
        .filter_map(|l| Some(l.split(' ').next()?.to_string()))
        .collect()
}

#[test]
fn the_wasm32_demo_links_no_markdown_crate() {
    let native = graph("luna-app", "x86_64-unknown-linux-gnu");
    assert!(
        native.iter().any(|c| c == "pulldown-cmark"),
        "operation files are read natively: {native:?}"
    );
    for package in ["luna-app", "fps-and-replay"] {
        let web = graph(package, "wasm32-unknown-unknown");
        assert!(web.iter().any(|c| c == "serde_json"), "{web:?}");
        assert!(
            !web.iter().any(|c| c.starts_with("pulldown-cmark")),
            "a Markdown crate is in the web graph of {package}: {web:?}"
        );
    }
}

#[test]
fn the_wasm32_demo_links_no_toml_crate() {
    // The demo and the module crates it links read their manifests as JSON their build scripts
    // wrote; only those build scripts read TOML.
    for package in [
        "fps-and-replay",
        "luna-example-hot-counter",
        "luna-example-hot-jump",
        "luna-example-armor",
    ] {
        let web = graph(package, "wasm32-unknown-unknown");
        assert!(web.iter().any(|c| c == "luna-abi"), "{web:?}");
        for parser in ["toml", "toml_edit", "toml_parser"] {
            assert!(
                !web.iter().any(|c| c == parser),
                "{parser} is in the web graph of {package}: {web:?}"
            );
        }
    }
}

#[test]
fn no_crate_of_the_workspace_depends_on_luna_format() {
    let out = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let packages = metadata["packages"].as_array().unwrap();
    assert!(
        packages.iter().any(|p| p["name"] == "luna-data"),
        "{metadata}"
    );
    for p in packages {
        assert_ne!(
            p["name"], "luna-format",
            "luna-format is a crate of the workspace"
        );
        for d in p["dependencies"].as_array().unwrap() {
            assert_ne!(
                d["name"], "luna-format",
                "{} depends on luna-format",
                p["name"]
            );
        }
    }
}
