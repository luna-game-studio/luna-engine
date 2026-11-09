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
