//! The cache's behaviour: budget, LRU order, idle time, pins, generations and statistics.

use luna_resource::{CacheStats, EvictReason, ResourceCache, ResourceRef};

fn cache(budget: u64, idle: u64) -> ResourceCache<u32, String> {
    ResourceCache::new(budget, idle)
}

#[test]
fn an_entry_is_found_by_key_and_read_by_reference() {
    let mut c = cache(0, 0);
    let r = c.insert(7, "seven".into(), 10, 1_000);
    assert_eq!(c.find(&7), Some(r));
    assert_eq!(c.find(&8), None);
    assert_eq!(c.get(r), Some(&"seven".to_string()));
    assert_eq!(c.get(ResourceRef::NONE), None);
    assert_eq!(c.bytes(), 10);
    assert_eq!(
        c.stats(),
        CacheStats {
            entries: 1,
            bytes: 10,
            hits: 1,
            misses: 1,
            inserted: 1,
            ..CacheStats::default()
        }
    );
}

#[test]
fn the_budget_evicts_the_least_recently_used_entry_first() {
    let mut c = cache(25, 0);
    let a = c.insert(1, "a".into(), 10, 0);
    let b = c.insert(2, "b".into(), 10, 10);
    let c3 = c.insert(3, "c".into(), 10, 20);
    c.touch(a, 30);
    let evicted = c.sweep(30);
    // b was used least recently; 5 bytes still over.
    assert_eq!(evicted.len(), 1);
    assert_eq!(
        (evicted[0].key, evicted[0].reason),
        (2, EvictReason::Budget)
    );
    assert_eq!(c.get(b), None);
    assert_eq!(c.get(a), Some(&"a".to_string()));
    assert_eq!(c.get(c3), Some(&"c".to_string()));
    assert_eq!(c.bytes(), 20);
    assert!(c.bytes() <= 25);
}

#[test]
fn a_touched_entry_is_not_the_first_to_go() {
    let mut c = cache(15, 0);
    let a = c.insert(1, "a".into(), 10, 0);
    let _b = c.insert(2, "b".into(), 10, 5);
    c.touch(a, 9);
    let evicted = c.sweep(10);
    assert_eq!(evicted[0].key, 2);
    assert!(c.get(a).is_some());
}

#[test]
fn pinned_entries_are_not_evicted_by_the_budget_or_by_idle_time() {
    let mut c = cache(5, 1_000);
    let r = c.insert(1, "a".into(), 10, 0);
    assert_eq!(c.acquire(r, 0), Some(&"a".to_string()));
    assert!(c.sweep(10_000_000).is_empty());
    assert_eq!(c.bytes(), 10);
    assert_eq!(c.stats().pinned, 1);
    assert_eq!(c.stats().entries, 1);
}

#[test]
fn releasing_the_last_reference_lets_the_entry_go() {
    let mut c = cache(5, 0);
    let r = c.insert(1, "a".into(), 10, 0);
    let r2 = c.find(&1).unwrap();
    assert_eq!(r, r2);
    assert_eq!(c.acquire(r, 0), Some(&"a".to_string()));
    assert_eq!(c.acquire(r, 0), Some(&"a".to_string()));
    // Two references on one entry: the entry is pinned once.
    assert_eq!(c.stats().pinned, 1);
    assert!(c.release(r, 0));
    assert_eq!(c.stats().pinned, 1);
    assert!(c.release(r2, 0));
    assert_eq!(c.stats().pinned, 0);
    assert!(!c.release(r, 0));
    let evicted = c.sweep(0);
    assert_eq!(evicted.len(), 1);
    assert_eq!(evicted[0].reason, EvictReason::Budget);
}

#[test]
fn idle_time_runs_from_the_release_of_the_last_reference() {
    let mut c = cache(0, 500);
    let r = c.insert(1, "a".into(), 10, 0);
    c.acquire(r, 0);
    c.acquire(r, 0);
    // Still held once: letting one reference go is not the end of its use.
    assert!(c.release(r, 5_000));
    assert!(c.release(r, 10_000));
    assert!(c.sweep(10_499).is_empty(), "idle for 499 ms only");
    let evicted = c.sweep(10_500);
    assert_eq!(evicted.len(), 1);
    assert_eq!(evicted[0].reason, EvictReason::Idle);
}

#[test]
fn the_budget_takes_the_entry_released_longest_ago() {
    let mut c = cache(15, 0);
    let a = c.insert(1, "a".into(), 10, 0);
    let b = c.insert(2, "b".into(), 10, 0);
    c.acquire(a, 0);
    c.acquire(b, 0);
    c.release(b, 100);
    c.release(a, 200);
    let evicted = c.sweep(300);
    assert_eq!(evicted.len(), 1);
    assert_eq!(evicted[0].key, 2, "`b` was let go first");
}

#[test]
fn idle_time_evicts_an_entry_only_after_it_passes() {
    let mut c = cache(0, 500);
    let _ = c.insert(1, "a".into(), 10, 1_000);
    assert!(c.sweep(1_499).is_empty());
    let evicted = c.sweep(1_500);
    assert_eq!(evicted.len(), 1);
    assert_eq!(evicted[0].reason, EvictReason::Idle);
    assert_eq!(evicted[0].key, 1);
    assert_eq!(c.len(), 0);
}

#[test]
fn idle_eviction_runs_even_when_the_cache_is_under_budget() {
    let mut c = cache(1_000_000, 100);
    let _ = c.insert(1, "a".into(), 10, 0);
    assert_eq!(c.sweep(50).len(), 0);
    assert_eq!(c.sweep(100).len(), 1);
}

#[test]
fn a_stale_reference_does_not_reach_a_reused_slot() {
    let mut c = cache(0, 0);
    let old = c.insert(1, "a".into(), 10, 0);
    let (removed, value) = c.remove(old).unwrap();
    assert_eq!((removed, value.as_str()), (1, "a"));
    let reused = c.insert(2, "b".into(), 10, 1);
    assert_eq!(reused.index, old.index, "the slot is reused");
    assert_ne!(reused.generation, old.generation);
    assert_eq!(c.get(old), None);
    assert_eq!(c.get(reused), Some(&"b".to_string()));
    assert!(!c.touch(old, 2));
    assert!(!c.release(old, 0));
    assert_eq!(c.acquire(old, 3), None);
}

#[test]
fn inserting_a_live_key_replaces_the_value_and_keeps_its_reference() {
    let mut c = cache(0, 0);
    let r = c.insert(1, "a".into(), 10, 0);
    let again = c.insert(1, "b".into(), 4, 5);
    assert_eq!(r, again);
    assert_eq!(c.get(r), Some(&"b".to_string()));
    assert_eq!(c.bytes(), 4);
    assert_eq!(c.len(), 1);
    assert_eq!(c.stats().inserted, 2);
}

#[test]
fn removing_returns_the_value_and_frees_its_bytes() {
    let mut c = cache(0, 0);
    let r = c.insert(1, "a".into(), 10, 0);
    let (_key, value) = c.remove(r).unwrap();
    assert_eq!(value, "a");
    assert_eq!(c.bytes(), 0);
    assert!(c.is_empty());
    assert_eq!(c.find(&1), None);
    assert!(c.remove(r).is_none());
}

#[test]
fn an_entry_can_be_found_and_removed_by_key() {
    let mut c = cache(0, 0);
    let r = c.insert(1, "a".into(), 10, 0);
    let (found, value) = c.remove_key(&1).unwrap();
    assert_eq!((found, value.as_str()), (r, "a"));
    assert_eq!(c.get(r), None);
}

#[test]
fn an_entry_larger_than_the_budget_is_kept_until_the_next_sweep() {
    let mut c = cache(5, 0);
    let r = c.insert(1, "a".into(), 10, 0);
    assert!(c.get(r).is_some());
    let evicted = c.sweep(0);
    assert_eq!(evicted.len(), 1);
    assert_eq!(evicted[0].reason, EvictReason::Budget);
    assert!(c.is_empty());
}

#[test]
fn shrinking_the_budget_evicts_on_the_next_sweep() {
    let mut c = cache(1_000, 0);
    let _ = c.insert(1, "a".into(), 10, 0);
    let _ = c.insert(2, "b".into(), 10, 0);
    assert!(c.sweep(0).is_empty());
    c.set_policy(10, 0);
    assert_eq!(c.budget_bytes(), 10);
    let evicted = c.sweep(0);
    assert_eq!(evicted.len(), 1);
    assert_eq!(c.bytes(), 10);
}

#[test]
fn a_sweep_hands_back_keys_values_and_reasons() {
    let mut c = cache(0, 100);
    let _ = c.insert(1, "a".into(), 3, 0);
    let _ = c.insert(2, "b".into(), 5, 0);
    let mut evicted = c.sweep(100);
    evicted.sort_by_key(|e| e.key);
    assert_eq!(evicted.len(), 2);
    assert_eq!(
        evicted
            .iter()
            .map(|e| (e.key, e.value.as_str(), e.bytes, e.reason))
            .collect::<Vec<_>>(),
        [
            (1, "a", 3, EvictReason::Idle),
            (2, "b", 5, EvictReason::Idle)
        ]
    );
    let stats = c.stats();
    assert_eq!((stats.evicted, stats.evicted_idle), (2, 2));
    assert_eq!(stats.evicted_bytes, 8);
}

#[test]
fn clearing_returns_every_value_and_empties_the_cache() {
    let mut c = cache(0, 0);
    let _ = c.insert(1, "a".into(), 3, 0);
    let _ = c.insert(2, "b".into(), 5, 0);
    let mut values: Vec<String> = c.clear().into_iter().map(|(_, v)| v).collect();
    values.sort();
    assert_eq!(values, ["a", "b"]);
    assert!(c.is_empty());
    assert_eq!(c.bytes(), 0);
    assert_eq!(c.stats().pinned, 0);
}

#[test]
fn a_zero_budget_and_zero_idle_time_disable_those_limits() {
    let mut c = cache(0, 0);
    let _ = c.insert(1, "a".into(), 1_000_000, 0);
    assert!(c.sweep(1_000_000_000).is_empty());
    assert_eq!(c.len(), 1);
}

#[test]
fn the_statistics_count_lookups_inserts_and_evictions() {
    let mut c = cache(10, 0);
    let a = c.insert(1, "a".into(), 5, 0);
    let _ = c.insert(2, "b".into(), 5, 1);
    let _ = c.insert(3, "c".into(), 5, 2);
    assert_eq!(c.find(&1), Some(a));
    assert_eq!(c.find(&9), None);
    assert_eq!(c.find(&2), Some(c.find(&2).unwrap()));
    let _ = c.sweep(3);
    let s = c.stats();
    assert_eq!(s.entries, 2);
    assert_eq!(s.bytes, 10);
    assert_eq!(s.inserted, 3);
    assert_eq!(s.hits, 3);
    assert_eq!(s.misses, 1);
    assert_eq!(s.evicted, 1);
    assert_eq!(s.evicted_budget, 1);
    assert_eq!(s.evicted_idle, 0);
    assert_eq!(s.evicted_bytes, 5);
}

#[test]
fn iter_lists_resident_entries_with_their_references_and_bytes() {
    let mut c = cache(0, 0);
    let a = c.insert(1, "a".into(), 5, 0);
    let b = c.insert(2, "b".into(), 7, 0);
    c.acquire(b, 0);
    let mut found: Vec<(ResourceRef, u32, String, u64)> = c
        .iter()
        .map(|(r, k, v, bytes)| (r, *k, v.clone(), bytes))
        .collect();
    found.sort_by_key(|f| f.1);
    assert_eq!(found, [(a, 1, "a".into(), 5), (b, 2, "b".into(), 7)]);
    assert_eq!(c.info(a), Some((&1, 5, 0)));
    assert_eq!(c.info(b), Some((&2, 7, 1)));
}

#[test]
fn info_of_a_stale_or_missing_reference_is_none() {
    let c = cache(0, 0);
    assert_eq!(c.info(ResourceRef::NONE), None);
    assert_eq!(
        c.info(ResourceRef {
            index: 4,
            generation: 1
        }),
        None
    );
}

#[test]
fn evicting_one_of_two_entries_leaves_the_pins_of_the_other() {
    let mut c = cache(6, 0);
    let a = c.insert(1, "a".into(), 5, 0);
    let b = c.insert(2, "b".into(), 5, 1);
    c.acquire(b, 1);
    let evicted = c.sweep(2);
    assert_eq!(evicted.len(), 1);
    assert_eq!(evicted[0].key, 1);
    assert_eq!(c.get(a), None);
    assert_eq!(c.get(b), Some(&"b".to_string()));
    assert_eq!(c.stats().pinned, 1);
    assert!(c.release(b, 2));
    assert_eq!(c.stats().pinned, 0);
}

#[test]
fn a_sweep_that_is_told_to_keep_an_entry_passes_over_it_for_the_next_one() {
    let mut c = cache(25, 0);
    let kept = c.insert(1, "a".into(), 10, 0);
    let _b = c.insert(2, "b".into(), 10, 10);
    let _c3 = c.insert(3, "c".into(), 10, 20);
    // 30 bytes over a 25-byte budget: key 1 was used least recently, but it is kept.
    let evicted = c.sweep_where(30, |r, _| r == kept);
    assert_eq!(evicted.len(), 1);
    assert_eq!(evicted[0].key, 2);
    assert_eq!(evicted[0].reason, EvictReason::Budget);
    assert_eq!(
        c.get(kept),
        Some(&"a".to_string()),
        "kept through the sweep"
    );
}

#[test]
fn a_sweep_that_keeps_everything_evicts_nothing_and_leaves_the_stats_alone() {
    let mut c = cache(0, 500);
    let a = c.insert(1, "a".into(), 10, 0);
    let evicted = c.sweep_where(10_000, |_, _| true);
    assert!(evicted.is_empty());
    assert_eq!(c.len(), 1);
    assert_eq!(c.stats().evicted, 0, "nothing counted as evicted");
    assert_eq!(c.get(a), Some(&"a".to_string()));
}

#[test]
fn a_sweep_when_due_runs_once_half_the_idle_time_has_passed() {
    let mut c = cache(0, 1_000);
    let _ = c.insert(1, "a".into(), 10, 0);
    assert!(c.sweep_when_due(0).is_some(), "the first call sweeps");
    assert!(c.sweep_when_due(499).is_none(), "not yet");
    assert!(c.sweep_when_due(500).is_some(), "half the idle time");
    assert!(c.sweep_when_due(999).is_none(), "not yet");
    assert!(c.sweep_when_due(1_000).is_some());
}

#[test]
fn a_sweep_when_due_is_a_second_apart_when_idle_eviction_is_off() {
    let mut c = cache(10, 0);
    let _ = c.insert(1, "a".into(), 4, 0);
    let _ = c.insert(2, "b".into(), 4, 0);
    assert!(c.sweep_when_due(0).is_some(), "the budget still applies");
    assert!(c.sweep_when_due(999).is_none());
    assert!(c.sweep_when_due(1_000).is_some());
}

#[test]
fn a_sweep_counts_as_the_last_one_so_the_interval_restarts_from_it() {
    let mut c = cache(0, 1_000);
    let _ = c.insert(1, "a".into(), 10, 0);
    assert!(c.sweep_due(0));
    c.sweep(0);
    assert!(!c.sweep_due(499), "the sweep just happened");
    assert!(c.sweep_due(500));

    let keep_all = |_: ResourceRef, _: &u32| true;
    c.sweep_where(500, keep_all);
    assert!(!c.sweep_due(999), "a filtered sweep counts too");
    assert!(c.sweep_due(1_000));
}

#[test]
fn a_sweep_is_due_when_the_clock_reads_earlier_than_the_last_sweep() {
    let mut c = cache(0, 1_000);
    c.sweep(1_000_000);
    assert!(
        c.sweep_due(10),
        "a time before the last sweep is another clock, not a short wait"
    );
    c.sweep(10);
    assert!(!c.sweep_due(20));
    assert!(c.sweep_due(510));
}
