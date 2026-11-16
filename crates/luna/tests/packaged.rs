//! A packaged build: its project, scenes and assets come from its pack, which it maps rather
//! than reads into memory. A counting allocator counts the bytes each thread allocates.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::Path;

use luna::Project;
use luna::luna_ecs::{Registry, Symbol};
use luna::luna_scene::{Name, PackEntry, write_pack};

struct Counting;

thread_local! {
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

fn count(bytes: usize) {
    // A thread whose locals are gone allocates uncounted.
    let _ = ALLOCATED.try_with(|a| a.set(a.get() + bytes as u64));
}

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size);
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The binary scene of one entity named `name`, holding blob `blob` with `bytes` if any.
fn scene(name: &str, blob: Option<&[u8]>) -> Vec<u8> {
    let mut w = Registry::new();
    let name = w.intern(name).0;
    let root = w.spawn((Name { name },));
    if let Some(bytes) = blob {
        let id = w.register_blob("game::texels");
        w.set_blob(root, id, bytes.to_vec());
    }
    w.snapshot_tree(root).unwrap()
}

fn id(text: &str) -> u64 {
    luna_data::AssetId::parse(text).unwrap().bits()
}

#[test]
fn a_packaged_project_runs_from_a_mapped_pack() {
    let texels: Vec<u8> = (0..8u32 << 20).map(|i| i as u8).collect();
    let project = r#"{"project":{"name":"Packed","main_scene":"@demo.scene.toml#4nqfxpn5nv","modules":["luna.scene","luna.assets"]}}"#;
    let entry = |id, kind: &str, path: &str, data| PackEntry {
        id,
        kind: kind.into(),
        path: path.into(),
        data,
    };
    let pack = write_pack(vec![
        entry(0, "project", "luna.json", project.into()),
        entry(
            id("4nqfxpn5nv"),
            "scene",
            "demo.scene.toml",
            scene("marker", None),
        ),
        entry(
            id("7n6g68cgg2"),
            "import",
            "big.png",
            scene("big", Some(&texels)),
        ),
    ]);
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("packaged.lpk");
    std::fs::write(&file, &pack).unwrap();

    let before = ALLOCATED.with(Cell::get);
    let project = Project::open(&file).unwrap();
    let allocated = ALLOCATED.with(Cell::get) - before;
    assert!(
        allocated < pack.len() as u64 / 10,
        "{allocated} bytes allocated to open a pack of {}",
        pack.len()
    );

    let mut app = project.app(&[]).unwrap();
    let mut names = vec![];
    let w = &mut app.registry;
    w.query::<&Name>().for_each(w, |n| names.push(n.name));
    let marker = names
        .iter()
        .filter(|&&n| app.registry.symbol_name(Symbol(n)) == Some("marker"));
    assert_eq!(marker.count(), 1, "the main scene, from the pack");
    let big = luna::luna_scene::load_path(&mut app.registry, "big.png").unwrap();
    let blob = app.registry.blob_id("game::texels").unwrap();
    assert!(
        app.registry.blob(big, blob) == Some(&texels[..]),
        "an asset from the pack"
    );
}

#[test]
fn docs_get_in_a_packed_project_returns_operations_from_the_pack() {
    let op = luna::luna_app::DocEntry {
        id: "op.packed.only".into(),
        kind: "operation".into(),
        summary: "Only the pack holds this.".into(),
        goal: "Read an operation from the pack.".into(),
        steps: vec!["Call `docs.get`.".into()],
        ..Default::default()
    };
    let project = r#"{"project":{"name":"Packed","modules":["luna.scene","luna.assets"]}}"#;
    let entry = |kind: &str, path: &str, data: Vec<u8>| PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data,
    };
    let pack = write_pack(vec![
        entry("project", "luna.json", project.into()),
        entry(
            "docs",
            "docs/luna.scene.json",
            serde_json::to_vec(&[op]).unwrap(),
        ),
    ]);
    let mut app = Project::from_pack(pack).unwrap().app(&[]).unwrap();
    let got = app
        .invoke("docs.get", serde_json::json!({ "id": "op.packed.only" }))
        .unwrap();
    assert_eq!(got["module"], "luna.scene");
    assert_eq!(got["entry"]["goal"], "Read an operation from the pack.");
    let embedded = app.invoke(
        "docs.get",
        serde_json::json!({ "id": "op.scene.save_load" }),
    );
    assert!(
        embedded.is_err(),
        "a packed project's operations are its pack's, as in the browser"
    );
    let reference = app.invoke("docs.get", serde_json::json!({ "id": "scene.load" }));
    assert!(reference.is_ok(), "reference entries come from the modules");
}

#[test]
fn a_packed_project_serves_component_entries_from_the_pack() {
    let transform = luna::luna_app::DocEntry {
        id: "luna-scene::Transform".into(),
        kind: "component".into(),
        summary: "The pack's transform.".into(),
        fields: vec![luna::luna_app::DocField {
            name: "translation".into(),
            ty: "f32[3]".into(),
            summary: "Where it is.".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let project = r#"{"project":{"name":"Packed","modules":["luna.scene","luna.assets"]}}"#;
    let entry = |kind: &str, path: &str, data: Vec<u8>| PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data,
    };
    let pack = write_pack(vec![
        entry("project", "luna.json", project.into()),
        entry(
            "docs",
            "docs/luna.scene.json",
            serde_json::to_vec(&[&transform]).unwrap(),
        ),
    ]);
    let mut app = Project::from_pack(pack).unwrap().app(&[]).unwrap();
    let got = app
        .invoke(
            "docs.get",
            serde_json::json!({ "id": "luna-scene::Transform" }),
        )
        .unwrap();
    assert_eq!(got["module"], "luna.scene");
    assert_eq!(got["entry"]["summary"], "The pack's transform.");
    assert_eq!(
        got["entry"]["fields"],
        serde_json::json!([{ "name": "translation", "type": "f32[3]", "summary": "Where it is." }])
    );
    let unpacked = app.invoke("docs.get", serde_json::json!({ "id": "luna-scene::Name" }));
    assert!(
        unpacked.is_err(),
        "a packed project reads no component file, as the browser has none"
    );
}

#[test]
fn docs_get_in_a_packed_project_serves_translations_from_the_pack() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("packed-translations");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("packages")).unwrap();
    let project = "[project]\nname = \"Packed\"\nmodules = [\"luna.scene\", \"luna.assets\"]\n";
    std::fs::write(root.join("luna.toml"), project).unwrap();
    let package = "[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"web.lpk\"\n\
                   docs = [\"en\", \"zh-CN\"]\n";
    std::fs::write(root.join("packages/web.package.toml"), package).unwrap();
    let mut native = Project::open(root.join("luna.toml"))
        .unwrap()
        .app(&[])
        .unwrap();
    native
        .invoke("asset.pack", serde_json::json!({ "package": "web" }))
        .unwrap();

    let mut packed = Project::open(root.join("web.lpk"))
        .unwrap()
        .app(&[])
        .unwrap();
    let ask = serde_json::json!({ "id": "op.scene.save_load", "lang": "zh-CN" });
    let served = packed.invoke("docs.get", ask.clone()).unwrap();
    assert_eq!(served["entry"]["lang"], "zh-CN", "{served}");
    assert!(
        served["entry"].get("stale").is_none(),
        "as fresh as the native store serves it: {served}"
    );
    assert_eq!(served, native.invoke("docs.get", ask).unwrap());
    let found = packed
        .invoke("docs.search", serde_json::json!({ "query": "预制体" }))
        .unwrap();
    assert_eq!(found["hits"][0]["id"], "op.scene.save_load", "{found}");
}

/// A packed project whose operations and Chinese translations of `luna.scene` are both cut
/// short, its docs read once.
#[test]
#[ignore = "run by a_broken_docs_file_in_a_pack_is_reported, which reads its stderr"]
fn reads_broken_docs_files_from_a_pack() {
    let project = r#"{"project":{"name":"Packed","modules":["luna.scene","luna.assets"]}}"#;
    let entry = |kind: &str, path: &str, data: &[u8]| PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data: data.to_vec(),
    };
    let pack = write_pack(vec![
        entry("project", "luna.json", project.as_bytes()),
        entry("docs", "docs/luna.scene.json", b"[{\"id\": \"op.cut"),
        entry(
            "docs",
            "docs/luna.scene.zh-CN.json",
            b"{\"op.scene.save_load\": {\"su",
        ),
    ]);
    let mut app = Project::from_pack(pack).unwrap().app(&[]).unwrap();
    app.invoke("docs.search", serde_json::json!({ "query": "" }))
        .unwrap();
}

#[test]
fn a_broken_docs_file_in_a_pack_is_reported() {
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "reads_broken_docs_files_from_a_pack",
            "--ignored",
            "--nocapture",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success(), "{stdout}");
    let stderr = String::from_utf8_lossy(&run.stderr);
    for file in ["docs/luna.scene.json", "docs/luna.scene.zh-CN.json"] {
        let said = format!("{file} in the pack: ");
        assert!(stderr.contains(&said), "{file} not reported: {stderr}");
    }
}

#[test]
fn an_example_index_past_the_english_examples_refuses_its_pack_file() {
    let op = luna::luna_app::DocEntry {
        id: "op.packed.wave".into(),
        kind: "operation".into(),
        summary: "Wave.".into(),
        examples: vec![luna::luna_app::DocExample {
            lang: "text".into(),
            title: "Once".into(),
            code: "wave\n".into(),
        }],
        ..Default::default()
    };
    let project = r#"{"project":{"name":"Packed","modules":["luna.scene","luna.assets"]}}"#;
    let entry = |kind: &str, path: &str, data: Vec<u8>| PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data,
    };
    for index in [
        usize::MAX.to_string(),
        "4000000000".into(),
        "2".into(),
        "0".into(),
    ] {
        let mut examples = serde_json::Map::new();
        examples.insert(index.clone(), serde_json::json!({ "title": "挥手" }));
        let table = serde_json::json!({ "op.packed.wave": {
            "summary": "挥手。", "source": "0000000000000000", "examples": examples } });
        let pack = write_pack(vec![
            entry("project", "luna.json", project.into()),
            entry(
                "docs",
                "docs/luna.scene.json",
                serde_json::to_vec(&[&op]).unwrap(),
            ),
            entry(
                "docs",
                "docs/luna.scene.zh-CN.json",
                table.to_string().into(),
            ),
        ]);
        let mut app = Project::from_pack(pack).unwrap().app(&[]).unwrap();
        let ask = serde_json::json!({ "id": "op.packed.wave", "lang": "zh-CN" });
        let got = app.invoke("docs.get", ask).unwrap();
        assert_eq!(
            got["entry"]["lang"], "en",
            "examples.{index} is not the entry's one example, examples.1: {got}"
        );
    }
}

const WAVE: &str = r#"+++
id = "op.ops.wave"
summary = "Wave at the camera."
+++

A unit waves.

1. Raise the hand.
2. Wave it.

## Example: Wave once

```text
wave
```

## Example: Wave twice

```text
wave
wave
```
"#;

/// The ops module's Chinese table: the goal, the steps and the second example's title
/// translated, the first example's title left to English; made from an older English.
const WAVE_ZH: &str = r#"["op.ops.wave"]
summary = "向镜头挥手。"
goal = "单位挥手。"
steps = ["举起手。", "挥动它。"]
examples.2.title = "挥两次"
source = "0000000000000000"
"#;

struct Ops;

impl luna::luna_app::Module for Ops {
    fn manifest(&self) -> luna::luna_app::ModuleManifest {
        luna::luna_app::ModuleManifest::new("game.ops", "0.1.0").docs_dir("crates/game-ops/docs")
    }
    fn docs(&self) -> Vec<luna::luna_app::DocFile> {
        vec![
            ("crates/game-ops/docs/wave.md", WAVE),
            ("crates/game-ops/docs/zh-CN.docs.toml", WAVE_ZH),
        ]
    }
    fn load(
        &mut self,
        _: &mut luna::luna_app::ModuleContext,
    ) -> Result<(), luna::luna_app::ModuleError> {
        Ok(())
    }
}

#[test]
fn a_translation_with_a_body_comes_back_from_a_pack_as_it_was_served() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("packed-body");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("packages")).unwrap();
    let project =
        "[project]\nname = \"Packed\"\nmodules = [\"luna.scene\", \"luna.assets\", \"game.ops\"]\n";
    std::fs::write(root.join("luna.toml"), project).unwrap();
    let package = "[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"web.lpk\"\n\
                   docs = [\"en\", \"zh-CN\"]\n";
    std::fs::write(root.join("packages/web.package.toml"), package).unwrap();
    let add = |app: &mut luna::App| app.add_module(Ops);
    let linked: [(&str, luna::AddLinked); 1] = [("game.ops", &add)];
    let mut native = Project::open(root.join("luna.toml"))
        .unwrap()
        .app(&linked)
        .unwrap();
    native
        .invoke("asset.pack", serde_json::json!({ "package": "web" }))
        .unwrap();
    let mut packed = Project::open(root.join("web.lpk"))
        .unwrap()
        .app(&linked)
        .unwrap();

    let ask = serde_json::json!({ "id": "op.ops.wave", "lang": "zh-CN" });
    let served = packed.invoke("docs.get", ask.clone()).unwrap();
    assert_eq!(served, native.invoke("docs.get", ask).unwrap());
    let e = &served["entry"];
    assert_eq!(
        (&e["lang"], &e["stale"]),
        (&serde_json::json!("zh-CN"), &serde_json::json!(true))
    );
    assert_eq!(e["goal"], "单位挥手。");
    assert_eq!(e["steps"], serde_json::json!(["举起手。", "挥动它。"]));
    let titles: Vec<&str> = e["examples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Wave once", "挥两次"], "{e}");
    assert_eq!(
        e["examples"][1]["code"], "wave\nwave\n",
        "example code stays English"
    );
}

#[test]
fn project_from_pack_reads_luna_json() {
    let project = serde_json::json!({
        "project": {
            "name": "Packed",
            "version": "0.1.0",
            "modules": ["luna.scene", "luna.assets"],
            "when": { "native": { "version": "0.2.0" }, "web": { "version": "0.3.0" } },
        },
        "singleton": { "luna.assets": { "AssetSettings": { "idle_ms": 1234 } } },
    });
    let entry = |path: &str, data: Vec<u8>| PackEntry {
        id: 0,
        kind: "project".into(),
        path: path.into(),
        data,
    };
    let pack = write_pack(vec![entry("luna.json", project.to_string().into())]);
    let project = Project::from_pack(pack).unwrap();
    assert_eq!(
        (project.name.as_str(), project.version.as_str()),
        ("Packed", "0.2.0"),
        "read with the build's tags"
    );
    let app = project.app(&[]).unwrap();
    let assets = app.registry.find_singleton("luna.assets").unwrap();
    let settings = app.registry.get::<luna::luna_scene::AssetSettings>(assets);
    assert_eq!(
        settings.unwrap().idle_ms,
        1234,
        "its singleton tables apply"
    );

    let text = "[project]\nname = \"Packed\"\n";
    let pack = write_pack(vec![entry("luna.toml", text.into())]);
    let err = Project::from_pack(pack).unwrap_err();
    assert!(err.contains("luna.json"), "a pack holds no TOML: {err}");
}
