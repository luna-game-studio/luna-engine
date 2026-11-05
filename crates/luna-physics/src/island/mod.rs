//! Simulation islands: groups of active bodies connected by constraints and contacts, solved
//! independently of each other (in parallel) and put to sleep as a whole.

mod splitter;
#[cfg(test)]
mod tests;

pub(crate) use splitter::{IslandSplits, LARGE_ISLAND_THRESHOLD, SPLIT_BATCH_SIZE};

use std::cmp::Reverse;
use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use rayon::prelude::*;

use crate::body::BodyId;

/// Follows the links of `index` to the lowest index of its island so far.
fn root(links: &[AtomicU32], mut index: u32) -> u32 {
    loop {
        let to = links[index as usize].load(Relaxed);
        if to == index {
            return index;
        }
        index = to;
    }
}

/// Lock-free union of the islands of two active bodies.
fn link(links: &[AtomicU32], first: u32, second: u32) {
    let (mut a, mut b) = (first, second);
    loop {
        a = root(links, a);
        b = root(links, b);
        if a != b {
            // The higher root joins the lower one. A root links to itself; if it no longer does,
            // another thread relinked it and we retry from the new roots.
            let (low, high) = (a.min(b), a.max(b));
            if links[high as usize]
                .compare_exchange_weak(high, low, Relaxed, Relaxed)
                .is_err()
            {
                continue;
            }
        }
        // Shorten the chains of the two inputs, unless another thread already did better.
        let lowest = a.min(b);
        links[first as usize].fetch_min(lowest, Relaxed);
        links[second as usize].fetch_min(lowest, Relaxed);
        return;
    }
}

/// Links the dynamic bodies of every item and records for each item the active index of a
/// dynamic body it moves.
fn link_all<T: Sync>(
    links: &[AtomicU32],
    items: &[T],
    bodies_of: impl Fn(&T) -> (Option<u32>, Option<u32>) + Sync + Send,
    out: &mut Vec<u32>,
) {
    items
        .par_iter()
        .with_min_len(64)
        .map(|c| match bodies_of(c) {
            (Some(a), Some(b)) => {
                link(links, a, b);
                a
            }
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => unreachable!("a constraint moves a dynamic body"),
        })
        .collect_into_vec(out);
}

/// Groups items by the island of their body (`links[i]` is the active index of the body of item
/// i), keeping their order within an island; `ends[i]` becomes the end of island i.
fn bucket(
    island_of_body: &[u32],
    num_islands: usize,
    links: &[u32],
    ends: &mut Vec<u32>,
    out: &mut Vec<u32>,
) {
    ends.clear();
    ends.resize(num_islands + 1, 0);
    for &body in links {
        ends[island_of_body[body as usize] as usize + 1] += 1;
    }
    for i in 1..num_islands {
        ends[i] += ends[i - 1];
    }
    out.clear();
    out.resize(links.len(), 0);
    for (c, &body) in links.iter().enumerate() {
        let start = &mut ends[island_of_body[body as usize] as usize];
        out[*start as usize] = c as u32;
        *start += 1;
    }
    ends.truncate(num_islands);
}

/// One island in the sorted island list.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Island {
    /// Range in `IslandBuilder::body_islands`.
    pub bodies: Range<u32>,
    /// Range in `IslandBuilder::constraint_islands`.
    pub constraints: Range<u32>,
    /// Range in `IslandBuilder::contact_islands`.
    pub contacts: Range<u32>,
    /// Position iterations the velocity solve decided on.
    pub num_position_steps: u32,
    /// Every body of the island has been at rest long enough.
    pub can_sleep: bool,
}

/// The velocity and position iterations of an island: the maximum of the overrides of its
/// constraints and of the bodies its contacts move, and at least the world defaults when any of
/// them asks for the default (override 0).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SolverSteps {
    velocity: u32,
    position: u32,
    default_velocity: bool,
    default_position: bool,
}

impl SolverSteps {
    pub fn add(&mut self, velocity_override: u32, position_override: u32) {
        self.velocity = self.velocity.max(velocity_override);
        self.position = self.position.max(position_override);
        self.default_velocity |= velocity_override == 0;
        self.default_position |= position_override == 0;
    }

    /// (velocity, position) iterations.
    pub fn finalize(self, settings: &crate::settings::PhysicsSettings) -> (u32, u32) {
        let mut v = self.velocity;
        let mut p = self.position;
        if self.default_velocity {
            v = v.max(settings.num_velocity_steps);
        }
        if self.default_position {
            p = p.max(settings.num_position_steps);
        }
        (v, p)
    }
}

/// Builds islands with a lock-free union-find over the active body list.
///
/// Every active body links to a body of its island with a lower active index; linking two bodies
/// points the higher root at the lower one with a compare-and-swap, so contacts can be linked from
/// many threads at once. The root of an island ends up being its lowest active index, whatever
/// order the links were made in.
#[derive(Default)]
pub(crate) struct IslandBuilder {
    links: Vec<AtomicU32>,
    island_of_body: Vec<u32>,
    island_ends: Vec<u32>,
    constraint_ends: Vec<u32>,
    contact_ends: Vec<u32>,
    sorted: Vec<u32>,
    /// Active bodies grouped by island (unsorted island order).
    pub body_islands: Vec<BodyId>,
    /// For every active constraint, the active index of a dynamic body it acts on.
    pub constraint_links: Vec<u32>,
    /// Active constraint positions grouped by island.
    pub constraint_islands: Vec<u32>,
    /// For every contact constraint, the active index of a dynamic body it acts on.
    pub contact_links: Vec<u32>,
    /// Contact constraint indices grouped by island.
    pub contact_islands: Vec<u32>,
    /// Islands, the ones with most constraints and contacts first.
    pub islands: Vec<Island>,
}

impl IslandBuilder {
    /// Makes room for `num_active` bodies, each its own island.
    pub fn prepare(&mut self, num_active: usize) {
        let len = self.links.len();
        if len < num_active {
            self.links
                .extend((len..num_active).map(|i| AtomicU32::new(i as u32)));
        }
    }

    /// Puts two active bodies in the same island. Safe to call from many threads at once.
    #[cfg(test)]
    pub fn link_bodies(&self, first: u32, second: u32) {
        link(&self.links, first, second);
    }

    /// Links the dynamic bodies of every contact (on all threads) and records for each contact a
    /// body whose island it belongs to. `bodies_of(c)` gives the active indices of the dynamic
    /// bodies contact `c` moves.
    pub fn link_contacts<T: Sync>(
        &mut self,
        contacts: &[T],
        bodies_of: impl Fn(&T) -> (Option<u32>, Option<u32>) + Sync + Send,
    ) {
        link_all(&self.links, contacts, bodies_of, &mut self.contact_links);
    }

    /// As `link_contacts` for the active constraints.
    pub fn link_constraints<T: Sync>(
        &mut self,
        constraints: &[T],
        bodies_of: impl Fn(&T) -> (Option<u32>, Option<u32>) + Sync + Send,
    ) {
        link_all(
            &self.links,
            constraints,
            bodies_of,
            &mut self.constraint_links,
        );
    }

    /// Groups the active bodies, the constraints and the contacts (`constraint_links` and
    /// `contact_links` must be filled) into islands, sorts the islands by constraint plus contact
    /// count and resets the links for the next step.
    pub fn finalize(&mut self, active: &[BodyId]) {
        let n = active.len();
        // Island index of every body, counting island sizes on the way. A body always links
        // lower, so the island of its link is known by the time we get to it.
        self.island_of_body.clear();
        self.island_ends.clear();
        self.island_ends.push(0);
        for i in 0..n {
            let to = self.links[i].load(Relaxed) as usize;
            if to != i {
                debug_assert!(to < i);
                let island = self.island_of_body[to];
                self.island_of_body.push(island);
                self.island_ends[island as usize + 1] += 1;
            } else {
                self.island_of_body.push(self.island_ends.len() as u32 - 1);
                self.island_ends.push(1);
            }
        }
        let num_islands = self.island_ends.len() - 1;
        for i in 1..num_islands {
            self.island_ends[i] += self.island_ends[i - 1];
        }
        self.body_islands.clear();
        self.body_islands.resize(n, BodyId::INVALID);
        for (i, &id) in active.iter().enumerate() {
            let start = &mut self.island_ends[self.island_of_body[i] as usize];
            self.body_islands[*start as usize] = id;
            *start += 1;
            self.links[i].store(i as u32, Relaxed);
        }
        self.island_ends.truncate(num_islands);

        bucket(
            &self.island_of_body,
            num_islands,
            &self.constraint_links,
            &mut self.constraint_ends,
            &mut self.constraint_islands,
        );
        bucket(
            &self.island_of_body,
            num_islands,
            &self.contact_links,
            &mut self.contact_ends,
            &mut self.contact_islands,
        );

        // Biggest islands first, so the longest jobs start first. Stable, so equal islands keep
        // the order of their lowest active index.
        let start_of = |ends: &[u32], i: usize| if i == 0 { 0 } else { ends[i - 1] };
        self.sorted.clear();
        self.sorted.extend(0..num_islands as u32);
        let (ends, constraint_ends, contact_ends) =
            (&self.island_ends, &self.constraint_ends, &self.contact_ends);
        let size = |ends: &[u32], i: usize| ends[i] - start_of(ends, i);
        self.sorted.sort_by_key(|&i| {
            let i = i as usize;
            Reverse(size(constraint_ends, i) + size(contact_ends, i))
        });
        self.islands.clear();
        self.islands.extend(self.sorted.iter().map(|&i| {
            let i = i as usize;
            Island {
                bodies: start_of(ends, i)..ends[i],
                constraints: start_of(constraint_ends, i)..constraint_ends[i],
                contacts: start_of(contact_ends, i)..contact_ends[i],
                num_position_steps: 0,
                can_sleep: false,
            }
        }));
    }

    /// Capacity of every buffer (to check that warmed up steps do not grow them).
    #[cfg(test)]
    pub fn capacities(&self) -> [usize; 11] {
        [
            self.constraint_ends.capacity(),
            self.constraint_links.capacity(),
            self.constraint_islands.capacity(),
            self.links.capacity(),
            self.island_of_body.capacity(),
            self.island_ends.capacity(),
            self.contact_ends.capacity(),
            self.body_islands.capacity(),
            self.contact_links.capacity(),
            self.contact_islands.capacity(),
            self.islands.capacity(),
        ]
    }
}
