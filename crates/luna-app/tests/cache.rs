use std::sync::{Arc, Mutex};

use luna_app::ModuleCache;
use luna_ecs::World;

static CACHE: ModuleCache<Mutex<&'static str>> = ModuleCache::new();

#[test]
fn each_world_finds_its_own_cache_until_the_owner_drops_it() {
    let (a, b) = (World::new(), World::new());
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
    let world = World::new();
    assert!(SLOT.read(&world).is_none());
    let owner = SLOT.own(&world, Some(vec![1]));
    SLOT.write(&world).unwrap().push(2);
    assert_eq!(*SLOT.read(&world).unwrap(), [1, 2]);
    let taken = SLOT.take(&world).unwrap();
    assert!(SLOT.read(&world).is_none(), "a taken slot reads as empty");
    assert!(SLOT.put(&world, taken));
    assert_eq!(SLOT.read(&world).unwrap().len(), 2);
    drop(owner);
    assert!(SLOT.read(&world).is_none());
    assert!(!SLOT.put(&world, vec![]));
}
