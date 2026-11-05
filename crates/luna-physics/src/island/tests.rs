use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::AtomicU32;

use rayon::prelude::*;

use super::*;
use crate::test_util::TestRandom;

/// Connected components by plain depth first search, each as a sorted set of body indices.
fn components(n: usize, links: &[(u32, u32)]) -> BTreeSet<Vec<u32>> {
    let mut adjacent = vec![Vec::new(); n];
    for &(a, b) in links {
        adjacent[a as usize].push(b);
        adjacent[b as usize].push(a);
    }
    let mut seen = vec![false; n];
    let mut result = BTreeSet::new();
    for start in 0..n {
        if seen[start] {
            continue;
        }
        let mut component = Vec::new();
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            component.push(i as u32);
            for &j in &adjacent[i] {
                if !seen[j as usize] {
                    seen[j as usize] = true;
                    stack.push(j as usize);
                }
            }
        }
        component.sort_unstable();
        result.insert(component);
    }
    result
}

fn ids(n: usize) -> Vec<BodyId> {
    (0..n as u32).map(|i| BodyId::new(i, 1)).collect()
}

#[test]
fn links_made_from_many_threads_give_the_connected_components() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(8)
        .build()
        .unwrap();
    let mut builder = IslandBuilder::default();
    for seed in 0..20 {
        let mut rng = TestRandom::new(seed);
        let n = 1 + (rng.next_u64() % 300) as usize;
        let links: Vec<(u32, u32)> = (0..(rng.next_u64() % 400))
            .map(|_| {
                (
                    (rng.next_u64() % n as u64) as u32,
                    (rng.next_u64() % n as u64) as u32,
                )
            })
            .collect();
        builder.prepare(n);
        pool.install(|| {
            links
                .par_iter()
                .for_each(|&(a, b)| builder.link_bodies(a, b))
        });
        // Contact c belongs to the first body of link c.
        builder.contact_links.clear();
        builder.contact_links.extend(links.iter().map(|l| l.0));
        let active = ids(n);
        builder.finalize(&active);

        let expected = components(n, &links);
        let found: BTreeSet<Vec<u32>> = builder
            .islands
            .iter()
            .map(|island| {
                let mut bodies: Vec<u32> = builder.body_islands
                    [island.bodies.start as usize..island.bodies.end as usize]
                    .iter()
                    .map(|id| id.index())
                    .collect();
                bodies.sort_unstable();
                bodies
            })
            .collect();
        assert_eq!(found, expected, "seed {seed}");

        // Every contact lands in the island of its body, in increasing order.
        let island_of: HashMap<u32, usize> = builder
            .islands
            .iter()
            .enumerate()
            .flat_map(|(i, island)| {
                builder.body_islands[island.bodies.start as usize..island.bodies.end as usize]
                    .iter()
                    .map(move |id| (id.index(), i))
            })
            .collect();
        for (i, island) in builder.islands.iter().enumerate() {
            let contacts = &builder.contact_islands
                [island.contacts.start as usize..island.contacts.end as usize];
            assert!(contacts.windows(2).all(|w| w[0] < w[1]));
            for &c in contacts {
                assert_eq!(island_of[&links[c as usize].0], i);
            }
        }
        // Most contacts first.
        let sizes: Vec<u32> = builder
            .islands
            .iter()
            .map(|i| i.contacts.len() as u32)
            .collect();
        assert!(sizes.windows(2).all(|w| w[0] >= w[1]));
    }
}

#[test]
fn islands_are_numbered_by_their_lowest_body_and_links_reset_for_the_next_step() {
    let mut builder = IslandBuilder::default();
    builder.prepare(5);
    builder.link_bodies(4, 1);
    builder.link_bodies(3, 2);
    builder.contact_links.clear();
    builder.finalize(&ids(5));
    let bodies: Vec<Vec<u32>> = builder
        .islands
        .iter()
        .map(|i| {
            builder.body_islands[i.bodies.start as usize..i.bodies.end as usize]
                .iter()
                .map(|id| id.index())
                .collect()
        })
        .collect();
    assert_eq!(bodies, vec![vec![0], vec![1, 4], vec![2, 3]]);

    builder.prepare(5);
    builder.finalize(&ids(5));
    assert_eq!(builder.islands.len(), 5);
}

#[test]
fn constraints_and_contacts_in_a_parallel_split_never_share_a_dynamic_body() {
    for seed in 0..10 {
        let mut rng = TestRandom::new(seed);
        let n = 200 + (rng.next_u64() % 200) as usize;
        // Contact c moves body a, and b unless b is static (None).
        let contacts: Vec<(u32, Option<u32>)> = (0..LARGE_ISLAND_THRESHOLD * 4)
            .map(|_| {
                let a = (rng.next_u64() % n as u64) as u32;
                let b = (rng.next_u64() % n as u64) as u32;
                (
                    a,
                    (b != a && !rng.next_u64().is_multiple_of(4)).then_some(b),
                )
            })
            .collect();
        let masks: Vec<AtomicU32> = (0..n).map(|_| AtomicU32::new(0)).collect();
        let order: Vec<u32> = (0..contacts.len() as u32).collect();
        let mut splits = IslandSplits::default();
        // The first quarter are constraints, the rest contacts (both index `contacts`).
        let (constraint_order, contact_order) = order.split_at(order.len() / 4);
        let bodies = |c: u32| {
            let (a, b) = contacts[c as usize];
            (Some(a), b)
        };
        splits.build(constraint_order, contact_order, &masks, bodies, bodies);

        let mut all = Vec::new();
        for s in 0..=splits.num_parallel_splits() {
            let (split_constraints, split_contacts) = splits.split(s);
            // Order within a split follows the solve order, constraints first.
            let split: Vec<u32> = split_constraints
                .iter()
                .chain(split_contacts)
                .copied()
                .collect();
            assert!(split.windows(2).all(|w| w[0] < w[1]));
            assert!(
                split_constraints
                    .iter()
                    .all(|&c| (c as usize) < order.len() / 4)
            );
            assert!(
                split_contacts
                    .iter()
                    .all(|&c| (c as usize) >= order.len() / 4)
            );
            if s < splits.num_parallel_splits() {
                assert!(split.len() >= 32);
                let mut used = BTreeSet::new();
                for &c in &split {
                    let (a, b) = contacts[c as usize];
                    assert!(used.insert(a), "seed {seed}: body {a} twice in split {s}");
                    if let Some(b) = b {
                        assert!(used.insert(b), "seed {seed}: body {b} twice in split {s}");
                    }
                }
            }
            all.extend_from_slice(&split);
        }
        all.sort_unstable();
        assert_eq!(all, order);
        assert!(splits.num_parallel_splits() > 0);
    }
}
