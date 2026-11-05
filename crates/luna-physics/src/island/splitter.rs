//! Splits a large island into groups of contacts that share no dynamic body, so each group can
//! be solved in parallel (greedy graph coloring, as in "High-Performance Physical Simulations on
//! Next-Generation Architecture with Many Cores" by Chen et al.).

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Islands with at least this many contacts are split.
pub(crate) const LARGE_ISLAND_THRESHOLD: usize = 128;
/// Contacts per parallel work item within a split.
pub(crate) const SPLIT_BATCH_SIZE: usize = 16;
/// Splits with fewer contacts than this go to the non-parallel split.
const SPLIT_COMBINE_THRESHOLD: u32 = 32;
const NUM_SPLITS: usize = 32;
/// The last split takes what does not fit elsewhere and is solved on one thread.
const NON_PARALLEL_SPLIT: usize = NUM_SPLITS - 1;

/// The contacts of one island grouped into splits.
#[derive(Default)]
pub(crate) struct IslandSplits {
    contacts: Vec<u32>,
    split_of: Vec<u8>,
    /// End of every parallel split in `contacts`, then of the non-parallel split.
    ends: Vec<u32>,
}

impl IslandSplits {
    /// Splits `contacts` (in solve order). `dynamic_bodies(c)` gives the active indices of the
    /// dynamic bodies contact `c` moves; `masks` holds per active body the splits it is in
    /// already and must be zero for the bodies of this island.
    pub fn build(
        &mut self,
        contacts: &[u32],
        masks: &[AtomicU32],
        dynamic_bodies: impl Fn(u32) -> (Option<u32>, Option<u32>),
    ) {
        // Each contact takes the lowest split that none of its bodies is in yet.
        let assign = |mask: u32| (!mask).trailing_zeros().min(NON_PARALLEL_SPLIT as u32);
        let mut counts = [0u32; NUM_SPLITS];
        self.split_of.clear();
        for &c in contacts {
            let split = match dynamic_bodies(c) {
                (Some(a), Some(b)) => {
                    let (ma, mb) = (&masks[a as usize], &masks[b as usize]);
                    let split = assign(ma.load(Relaxed) | mb.load(Relaxed));
                    ma.fetch_or(1 << split, Relaxed);
                    mb.fetch_or(1 << split, Relaxed);
                    split
                }
                (Some(a), None) | (None, Some(a)) => {
                    let m = &masks[a as usize];
                    let split = assign(m.load(Relaxed));
                    m.fetch_or(1 << split, Relaxed);
                    split
                }
                (None, None) => unreachable!("a contact constraint moves a dynamic body"),
            };
            counts[split as usize] += 1;
            self.split_of.push(split as u8);
        }

        // Small splits are not worth a parallel pass; the rest keep their order.
        let mut remap = [0u8; NUM_SPLITS];
        let mut sizes = [0u32; NUM_SPLITS];
        let mut num_splits = 0;
        for s in 0..NUM_SPLITS {
            if s < NON_PARALLEL_SPLIT && counts[s] < SPLIT_COMBINE_THRESHOLD {
                remap[s] = NON_PARALLEL_SPLIT as u8;
                counts[NON_PARALLEL_SPLIT] += counts[s];
            } else {
                let target = if s < NON_PARALLEL_SPLIT {
                    num_splits += 1;
                    num_splits - 1
                } else {
                    num_splits
                };
                remap[s] = target as u8;
                sizes[target] = counts[s];
            }
        }
        // The non-parallel split is stored right after the parallel ones.
        self.ends.clear();
        let mut end = 0;
        for &size in &sizes[..=num_splits] {
            end += size;
            self.ends.push(end);
        }
        let mut next: [u32; NUM_SPLITS] = [0; NUM_SPLITS];
        next[1..=num_splits].copy_from_slice(&self.ends[..num_splits]);
        self.contacts.clear();
        self.contacts.resize(contacts.len(), 0);
        for (&c, &split) in contacts.iter().zip(&self.split_of) {
            let s = remap[split as usize] as usize;
            let s = if s == NON_PARALLEL_SPLIT {
                num_splits
            } else {
                s
            };
            self.contacts[next[s] as usize] = c;
            next[s] += 1;
        }
    }

    /// Number of splits whose contacts can be solved in parallel.
    pub fn num_parallel_splits(&self) -> usize {
        self.ends.len() - 1
    }

    /// The contacts of split `s`; `num_parallel_splits()` is the non-parallel split.
    pub fn split(&self, s: usize) -> &[u32] {
        let start = if s == 0 { 0 } else { self.ends[s - 1] };
        &self.contacts[start as usize..self.ends[s] as usize]
    }
}
