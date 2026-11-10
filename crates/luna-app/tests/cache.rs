use std::sync::{Arc, Mutex};

use luna_app::ModuleCache;
use luna_ecs::Registry;

static CACHE: ModuleCache<Mutex<&'static str>> = ModuleCache::new();

#[test]
fn each_registry_finds_its_own_cache_until_the_owner_drops_it() {
    let (a, b) = (Registry::new(), Registry::new());
    let (ca, cb) = (Arc::new(Mutex::new("a")), Arc::new(Mutex::new("b")));
    CACHE.set(&a, &ca);
    CACHE.set(&b, &cb);
    assert_eq!(*CACHE.get(&a).unwrap().lock().unwrap(), "a");
    assert_eq!(*CACHE.get(&b).unwrap().lock().unwrap(), "b");
    drop(ca);
    assert!(CACHE.get(&a).is_none());
    CACHE.clear(&b);
    assert!(CACHE.get(&b).is_none());
    assert_eq!(*cb.lock().unwrap(), "b");
}

static SLOT: luna_app::Slot<Vec<u32>> = luna_app::Slot::new();

#[test]
fn a_slot_is_read_written_taken_and_put_back_while_its_owner_lives() {
    let registry = Registry::new();
    assert!(SLOT.read(&registry).is_none());
    let owner = SLOT.own(&registry, Some(vec![1]));
    SLOT.write(&registry).unwrap().push(2);
    assert_eq!(*SLOT.read(&registry).unwrap(), [1, 2]);
    let taken = SLOT.take(&registry).unwrap();
    assert!(
        SLOT.read(&registry).is_none(),
        "a taken slot reads as empty"
    );
    assert!(SLOT.put(&registry, taken));
    assert_eq!(SLOT.read(&registry).unwrap().len(), 2);
    drop(owner);
    assert!(SLOT.read(&registry).is_none());
    assert!(!SLOT.put(&registry, vec![]));
}
