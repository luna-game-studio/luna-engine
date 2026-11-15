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
    let project = "[project]\nname = \"Packed\"\nmain_scene = @demo.scene.toml#4nqfxpn5nv\n\
                   modules = [luna.scene, luna.assets]\n";
    let entry = |id, kind: &str, path: &str, data| PackEntry {
        id,
        kind: kind.into(),
        path: path.into(),
        data,
    };
    let pack = write_pack(vec![
        entry(0, "project", "project.luna", project.into()),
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
    let project = "[project]\nname = \"Packed\"\nmodules = [luna.scene, luna.assets]\n";
    let entry = |kind: &str, path: &str, data: Vec<u8>| PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data,
    };
    let pack = write_pack(vec![
        entry("project", "project.luna", project.into()),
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
fn docs_get_in_a_packed_project_serves_translations_from_the_pack() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("packed-translations");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("packages")).unwrap();
    let project = "[project]\nname = \"Packed\"\nmodules = [luna.scene, luna.assets]\n";
    std::fs::write(root.join("project.luna"), project).unwrap();
    let package = "[package web]\nplatform = web\nprofile = release\noutput = \"web.lpk\"\n\
                   docs = [en, zh-Hans]\n";
    std::fs::write(root.join("packages/web.luna"), package).unwrap();
    let mut native = Project::open(root.join("project.luna"))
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
    let ask = serde_json::json!({ "id": "op.scene.save_load", "lang": "zh-Hans" });
    let served = packed.invoke("docs.get", ask.clone()).unwrap();
    assert_eq!(served["entry"]["lang"], "zh-Hans", "{served}");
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
    let project = "[project]\nname = \"Packed\"\nmodules = [luna.scene, luna.assets]\n";
    let entry = |kind: &str, path: &str, data: &[u8]| PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data: data.to_vec(),
    };
    let pack = write_pack(vec![
        entry("project", "project.luna", project.as_bytes()),
        entry("docs", "docs/luna.scene.json", b"[{\"id\": \"op.cut"),
        entry(
            "docs",
            "docs/luna.scene.zh-Hans.json",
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
    for file in ["docs/luna.scene.json", "docs/luna.scene.zh-Hans.json"] {
        let said = format!("{file} in the pack: ");
        assert!(stderr.contains(&said), "{file} not reported: {stderr}");
    }
}
