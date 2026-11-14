//! The copies a load from a pack makes: each payload byte is copied once, from the pack into the
//! Registry. A counting allocator counts the bytes each thread allocates.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use luna_app::App;
use luna_ecs::{Entity, Registry};
use luna_resource::{ResourceModule, advance_clock};
use luna_scene::{Asset, AssetsModule, Name, Pack, PackEntry, SceneModule, write_pack};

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
        // A grown block may be a new one the old bytes were copied into.
        count(size);
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The bytes this thread allocated while `f` ran, and what it returned.
fn allocated_by<T>(f: impl FnOnce() -> T) -> (u64, T) {
    let before = ALLOCATED.with(Cell::get);
    let out = f();
    (ALLOCATED.with(Cell::get) - before, out)
}

const ID: u64 = 0x1234_5678;
const TEXELS: &str = "game::texels";
const WORD: &str = "game::word";
/// The payload: 4 MiB of texels on the import's root and 1 MiB on its part `lid`.
const PAYLOAD: u64 = 5 << 20;

/// An App with `luna.assets` over a pack holding one import: a root with blob `TEXELS` and a
/// part `lid` with blob `WORD`.
fn app() -> App {
    let mut w = Registry::new();
    let (texels, word) = (w.register_blob(TEXELS), w.register_blob(WORD));
    let root = w.spawn_empty();
    w.set_blob(root, texels, vec![7; 4 << 20]);
    let name = w.intern("lid").0;
    let lid = w.spawn((Name { name },));
    w.set_blob(lid, word, vec![9; 1 << 20]);
    w.attach(lid, root, None).unwrap();
    let pack = write_pack(vec![PackEntry {
        id: ID,
        kind: "import".into(),
        path: "big.bin".into(),
        data: w.snapshot_tree(root).unwrap(),
    }]);
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app.add_module(SceneModule).unwrap();
    let nowhere = concat!(env!("CARGO_TARGET_TMPDIR"), "/residency-copies-no-project");
    let packs = vec![Pack::read(pack).unwrap()];
    app.add_module(AssetsModule::new(nowhere).with_packs(packs))
        .unwrap();
    app
}

/// The bytes of the payload `asset`'s tree holds.
fn payload(app: &App, asset: Entity) -> u64 {
    let w = &app.registry;
    let lid = w.children(asset).next().unwrap();
    let held = |e, name| w.blob(e, w.blob_id(name).unwrap()).map_or(0, <[u8]>::len);
    (held(asset, TEXELS) + held(lid, WORD)) as u64
}

#[test]
fn a_first_load_from_a_pack_allocates_each_payload_byte_once() {
    let mut app = app();
    let (bytes, loaded) = allocated_by(|| luna_scene::load_asset(&mut app.registry, ID, ""));
    let a = loaded.unwrap();
    assert_eq!(payload(&app, a), PAYLOAD);
    assert!(
        bytes <= PAYLOAD * 11 / 10,
        "{bytes} bytes allocated for a payload of {PAYLOAD}"
    );
}

#[test]
fn a_reload_from_a_pack_allocates_each_payload_byte_once() {
    let mut app = app();
    let a = luna_scene::load_asset(&mut app.registry, ID, "").unwrap();
    advance_clock(&app.registry, 11_000);
    app.update();
    assert_eq!(app.registry.get::<Asset>(a).unwrap().state, Asset::UNLOADED);
    assert_eq!(payload(&app, a), 0);

    let (bytes, loaded) = allocated_by(|| luna_scene::load_asset(&mut app.registry, ID, ""));
    assert_eq!(loaded, Ok(a), "into the same entities");
    assert_eq!(payload(&app, a), PAYLOAD);
    assert!(
        bytes <= PAYLOAD * 11 / 10,
        "{bytes} bytes allocated for a payload of {PAYLOAD}"
    );
}
