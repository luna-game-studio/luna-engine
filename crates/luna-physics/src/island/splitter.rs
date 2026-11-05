//! Splits a large island into groups of constraints and contacts that share no dynamic body, so each group can
//! be solved in parallel (greedy graph coloring, as in "High-Performance Physical Simulations on
//! Next-Generation Architecture with Many Cores" by Chen et al.).

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Islands with at least this many constraints plus contacts are split.
pub(crate) const LARGE_ISLAND_THRESHOLD: usize = 128;
/// Constraints plus contacts per parallel work item within a split.
pub(crate) const SPLIT_BATCH_SIZE: usize = 16;
/// Splits with fewer items than this go to the non-parallel split.
const SPLIT_COMBINE_THRESHOLD: u32 = 32;
const NUM_SPLITS: usize = 32;
/// The last split takes what does not fit elsewhere and is solved on one thread.
const NON_PARALLEL_SPLIT: usize = NUM_SPLITS - 1;

/// The constraints and contacts of one island grouped into splits.
#[derive(Default)]
pub(crate) struct IslandSplits {
    /// Per split its constraints, then its contacts.
    items: Vec<u32>,
    split_of: Vec<u8>,
    /// End of every parallel split in `items`, then of the non-parallel split.
    ends: Vec<u32>,
    /// Number of constraints at the start of every split.
    num_constraints: Vec<u32>,
}

impl IslandSplits {
    /// Splits `constraints` and `contacts` (each in solve order). `constraint_bodies(c)` and
    /// `contact_bodies(c)` give the active indices of the dynamic bodies an item moves; `masks`
    /// holds per active body the splits it is in already and must be zero for the bodies of this
    /// island. Contacts are assigned first.
    pub fn build(
        &mut self,
        constraints: &[u32],
        contacts: &[u32],
        masks: &[AtomicU32],
        constraint_bodies: impl Fn(u32) -> (Option<u32>, Option<u32>),
        contact_bodies: impl Fn(u32) -> (Option<u32>, Option<u32>),
    ) {
        // Each item takes the lowest split that none of its bodies is in yet.
        let assign = |bodies: (Option<u32>, Option<u32>)| {
            let lowest = |mask: u32| (!mask).trailing_zeros().min(NON_PARALLEL_SPLIT as u32);
            match bodies {
                (Some(a), Some(b)) => {
                    let (ma, mb) = (&masks[a as usize], &masks[b as usize]);
                    let split = lowest(ma.load(Relaxed) | mb.load(Relaxed));
                    ma.fetch_or(1 << split, Relaxed);
                    mb.fetch_or(1 << split, Relaxed);
                    split
                }
                (Some(a), None) | (None, Some(a)) => {
                    let m = &masks[a as usize];
                    let split = lowest(m.load(Relaxed));
                    m.fetch_or(1 << split, Relaxed);
                    split
                }
                // A constraint with bodies the masks do not track.
                (None, None) => NON_PARALLEL_SPLIT as u32,
            }
        };
        let mut contact_counts = [0u32; NUM_SPLITS];
        let mut constraint_counts = [0u32; NUM_SPLITS];
        self.split_of.clear();
        for &c in contacts {
            let split = assign(contact_bodies(c));
            contact_counts[split as usize] += 1;
            self.split_of.push(split as u8);
        }
        for &c in constraints {
            let split = assign(constraint_bodies(c));
            constraint_counts[split as usize] += 1;
            self.split_of.push(split as u8);
        }

        // Small splits are not worth a parallel pass; the rest keep their order.
        let mut remap = [0usize; NUM_SPLITS];
        let mut sizes = [(0u32, 0u32); NUM_SPLITS];
        let mut num_splits = 0;
        for s in 0..NUM_SPLITS {
            if s < NON_PARALLEL_SPLIT
                && constraint_counts[s] + contact_counts[s] < SPLIT_COMBINE_THRESHOLD
            {
                remap[s] = NON_PARALLEL_SPLIT;
                constraint_counts[NON_PARALLEL_SPLIT] += constraint_counts[s];
                contact_counts[NON_PARALLEL_SPLIT] += contact_counts[s];
            } else {
                let target = if s < NON_PARALLEL_SPLIT {
                    num_splits += 1;
                    num_splits - 1
                } else {
                    num_splits
                };
                remap[s] = target;
                sizes[target] = (constraint_counts[s], contact_counts[s]);
            }
        }
        // The non-parallel split is stored right after the parallel ones.
        for r in &mut remap {
            if *r == NON_PARALLEL_SPLIT {
                *r = num_splits;
            }
        }
        self.ends.clear();
        self.num_constraints.clear();
        let mut next_constraint = [0u32; NUM_SPLITS];
        let mut next_contact = [0u32; NUM_SPLITS];
        let mut end = 0;
        for (s, &(n_constraints, n_contacts)) in sizes[..=num_splits].iter().enumerate() {
            next_constraint[s] = end;
            next_contact[s] = end + n_constraints;
            end += n_constraints + n_contacts;
            self.ends.push(end);
            self.num_constraints.push(n_constraints);
        }
        self.items.clear();
        self.items.resize(end as usize, 0);
        let (contact_splits, constraint_splits) = self.split_of.split_at(contacts.len());
        for (&c, &split) in contacts.iter().zip(contact_splits) {
            let s = remap[split as usize];
            self.items[next_contact[s] as usize] = c;
            next_contact[s] += 1;
        }
        for (&c, &split) in constraints.iter().zip(constraint_splits) {
            let s = remap[split as usize];
            self.items[next_constraint[s] as usize] = c;
            next_constraint[s] += 1;
        }
    }

    /// Number of splits whose items can be solved in parallel.
    pub fn num_parallel_splits(&self) -> usize {
        self.ends.len() - 1
    }

    /// The constraints and the contacts of split `s`; `num_parallel_splits()` is the
    /// non-parallel split.
    pub fn split(&self, s: usize) -> (&[u32], &[u32]) {
        let start = if s == 0 { 0 } else { self.ends[s - 1] } as usize;
        let mid = start + self.num_constraints[s] as usize;
        (
            &self.items[start..mid],
            &self.items[mid..self.ends[s] as usize],
        )
    }
}
