//! The demo's assets import through their descriptions, and a second start of the demo reads
//! every one from the import cache instead of importing it.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::luna_scene::{Asset, AssetId};

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for item in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(item.file_name());
        if item.file_name() == ".luna-cache" {
            continue;
        }
        if item.file_type().unwrap().is_dir() {
            copy(&item.path(), &target);
        } else {
            std::fs::copy(item.path(), target).unwrap();
        }
    }
}

fn start(root: &Path) -> luna::App {
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    fps_and_replay::app_in(config, root.to_str().unwrap())
}

/// The import cache's entries and when each was written.
fn entries(root: &Path) -> Vec<(PathBuf, SystemTime)> {
    let dir = root.join(".luna-cache/imports");
    let mut all: Vec<(PathBuf, SystemTime)> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|f| (f.path(), f.metadata().unwrap().modified().unwrap()))
        .collect();
    all.sort();
    all
}

#[test]
fn the_demo_imports_through_descriptions_and_its_second_start_imports_nothing() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("demo-imports");
    let _ = std::fs::remove_dir_all(&root);
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"), &root);

    let mut first = start(&root);
    let mut ids = vec![];
    first
        .registry
        .query::<(&Asset, &AssetId)>()
        .for_each(&mut first.registry, |(a, id)| {
            ids.push((id.to_string(), a.state))
        });
    ids.sort();
    let ready = |id: &str| (id.to_string(), Asset::READY);
    let described = [
        "14xjzccnr6",
        "7n6g68cgg2",
        "c3x8w2m5qa",
        "dft8zxpkbx",
        "kna1gt9a62",
        "kzxwez5rts",
    ]
    .map(ready);
    assert_eq!(ids, described, "the descriptions' ids");
    drop(first);
    let written = entries(&root);
    let names: Vec<String> = written
        .iter()
        .map(|e| e.0.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "14xjzccnr6.scene",
            "7n6g68cgg2.scene",
            "c3x8w2m5qa.scene",
            "dft8zxpkbx.scene",
            "kna1gt9a62.scene",
            "kzxwez5rts.scene"
        ]
    );

    let mut second = start(&root);
    assert_eq!(entries(&root), written, "every import came from the cache");
    let mut states = vec![];
    second
        .registry
        .query::<(&Asset, &AssetId)>()
        .for_each(&mut second.registry, |(a, id)| {
            states.push((id.to_string(), a.state))
        });
    states.sort();
    assert_eq!(states, described);
}
