//! Maps poses between a low detail (ragdoll) skeleton and a high detail (animation) skeleton.

use crate::math::{Affine3A, Mat3A, Vec3A};
use crate::skeleton::{Skeleton, quat_from_to};

/// A joint of skeleton 1 that corresponds to a joint of skeleton 2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mapping {
    pub joint_idx1: usize,
    pub joint_idx2: usize,
    /// Takes the joint from skeleton 1 to skeleton 2 (in the joint's space).
    pub joint1_to_2: Affine3A,
    pub joint2_to_1: Affine3A,
}

/// Two mapped joints with joints in between in skeleton 2 that have no counterpart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chain {
    /// The chain in skeleton 1, from the upper mapped joint to the lower one.
    pub joint_indices1: Vec<usize>,
    /// The same chain in skeleton 2, with the joints in between.
    pub joint_indices2: Vec<usize>,
}

/// A joint of skeleton 2 that has no counterpart; it follows its local pose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unmapped {
    pub joint_idx: usize,
    pub parent_joint_idx: Option<usize>,
}

/// A joint of skeleton 2 whose translation relative to its parent is fixed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Locked {
    pub joint_idx: usize,
    pub parent_joint_idx: Option<usize>,
    /// Translation in the neutral pose (relative to the parent).
    pub translation: Vec3A,
}

/// Maps poses from skeleton 1 (the low detail ragdoll) to skeleton 2 (the high detail
/// animation skeleton) and back. Skeleton 2 has the hierarchy of skeleton 1 but may add joints
/// between mapped joints, above the root and below the leaves.
#[derive(Clone, Debug, Default)]
pub struct SkeletonMapper {
    mappings: Vec<Mapping>,
    chains: Vec<Chain>,
    unmapped: Vec<Unmapped>,
    locked: Vec<Locked>,
}

impl SkeletonMapper {
    /// Joints map when their names are equal.
    pub fn default_can_map_joint(s1: &Skeleton, j1: usize, s2: &Skeleton, j2: usize) -> bool {
        s1.joint(j1).name == s2.joint(j2).name
    }

    /// Finds the mappings, chains and unmapped joints from the model space neutral poses of both
    /// skeletons (mapped joints should be at the same positions in both). Each joint of
    /// skeleton 1 maps to the first joint of skeleton 2 that `can_map` accepts.
    pub fn initialize(
        &mut self,
        skeleton1: &Skeleton,
        neutral_pose1: &[Affine3A],
        skeleton2: &Skeleton,
        neutral_pose2: &[Affine3A],
        can_map: impl Fn(&Skeleton, usize, &Skeleton, usize) -> bool,
    ) {
        debug_assert!(
            self.mappings.is_empty() && self.chains.is_empty() && self.unmapped.is_empty()
        );
        let (n1, n2) = (skeleton1.joint_count(), skeleton2.joint_count());
        debug_assert!(n1 <= n2, "skeleton 1 should be the low detail skeleton");
        let mut mapped1 = vec![false; n1];
        let mut mapped2 = vec![false; n2];

        for j1 in 0..n1 {
            if let Some(j2) = (0..n2).find(|&j2| can_map(skeleton1, j1, skeleton2, j2)) {
                let joint1_to_2 = neutral_pose1[j1].inverse() * neutral_pose2[j2];
                self.mappings.push(Mapping {
                    joint_idx1: j1,
                    joint_idx2: j2,
                    joint1_to_2,
                    joint2_to_1: joint1_to_2.inverse(),
                });
                mapped1[j1] = true;
                mapped2[j2] = true;
            }
        }

        // For each mapped joint, the longest chain of unmappable joints in skeleton 2 that leads
        // down to another mapped joint, if skeleton 1 has the same chain without them.
        let mut cur_chain = Vec::new();
        for m1 in 0..self.mappings.len() {
            let mut chain2 = Vec::new();
            let mut chain2_m = 0;
            let start = self.mappings[m1].joint_idx2;
            for m2 in m1 + 1..self.mappings.len() {
                let (cur, chain) = walk_up(
                    skeleton2,
                    self.mappings[m2].joint_idx2,
                    start,
                    &mapped2,
                    &mut cur_chain,
                );
                if cur == Some(start) && chain.len() > 2 && chain.len() > chain2.len() {
                    std::mem::swap(&mut chain2, chain);
                    chain2_m = m2;
                }
            }
            if chain2.is_empty() {
                continue;
            }
            let start1 = self.mappings[m1].joint_idx1;
            let mut chain1 = Vec::new();
            let (cur, _) = walk_up(
                skeleton1,
                self.mappings[chain2_m].joint_idx1,
                start1,
                &mapped1,
                &mut chain1,
            );
            if cur == Some(start1) {
                chain1.reverse();
                chain2.reverse();
                chain1.iter().for_each(|&j| mapped1[j] = true);
                chain2.iter().for_each(|&j| mapped2[j] = true);
                self.chains.push(Chain {
                    joint_indices1: chain1,
                    joint_indices2: chain2,
                });
            }
        }

        for (j2, _) in mapped2.iter().enumerate().filter(|(_, m)| !**m) {
            self.unmapped.push(Unmapped {
                joint_idx: j2,
                parent_joint_idx: skeleton2.joint(j2).parent_joint_index,
            });
        }
    }

    /// Fixes the translation of the joints of skeleton 2 flagged in `locked` (one flag per
    /// joint) to their translation in the neutral pose. Constraints always stretch a little
    /// under stress; this hides that stretch at the cost of the pose differing from the
    /// simulation.
    pub fn lock_translations(
        &mut self,
        skeleton2: &Skeleton,
        locked: &[bool],
        neutral_pose2: &[Affine3A],
    ) {
        debug_assert!(skeleton2.are_joints_correctly_ordered());
        for (i, _) in locked.iter().enumerate().filter(|(_, l)| **l) {
            let parent = skeleton2.joint(i).parent_joint_index;
            let translation = match parent {
                Some(p) => neutral_pose2[p]
                    .inverse()
                    .transform_point3a(neutral_pose2[i].translation),
                None => neutral_pose2[i].translation,
            };
            self.locked.push(Locked {
                joint_idx: i,
                parent_joint_idx: parent,
                translation,
            });
        }
    }

    /// After `initialize`, locks the translations of every joint of skeleton 2 below the first
    /// mapped joint (that joint itself places the whole ragdoll and stays free).
    pub fn lock_all_translations(&mut self, skeleton2: &Skeleton, neutral_pose2: &[Affine3A]) {
        debug_assert!(!self.mappings.is_empty(), "call initialize first");
        debug_assert!(skeleton2.are_joints_correctly_ordered());
        let root = self.mappings[0].joint_idx2;
        let n = skeleton2.joint_count();
        let mut locked = vec![false; n];
        locked[root] = true;
        for i in root + 1..n {
            if let Some(p) = skeleton2.joint(i).parent_joint_index {
                locked[i] = locked[p];
            }
        }
        locked[root] = false;
        self.lock_translations(skeleton2, &locked, neutral_pose2);
    }

    /// Maps a model space pose of skeleton 1 to a model space pose of skeleton 2. Mapped joints
    /// are copied, chains are turned towards the next joint of skeleton 1 (their in-between
    /// joints keep their local transforms from `pose2_local_space`), and unmapped joints follow
    /// their local transforms.
    pub fn map(
        &self,
        pose1_model_space: &[Affine3A],
        pose2_local_space: &[Affine3A],
        pose2_model_space: &mut [Affine3A],
    ) {
        for m in &self.mappings {
            pose2_model_space[m.joint_idx2] = pose1_model_space[m.joint_idx1] * m.joint1_to_2;
        }

        for c in &self.chains {
            let (first2, last2) = (c.joint_indices2[0], *c.joint_indices2.last().unwrap());
            let chain_start = pose2_model_space[first2];
            let chain_end = c.joint_indices2[1..]
                .iter()
                .fold(chain_start, |m, &j| m * pose2_local_space[j]);
            let actual = chain_end.translation - chain_start.translation;
            let desired = pose1_model_space[*c.joint_indices1.last().unwrap()].translation
                - pose1_model_space[c.joint_indices1[0]].translation;
            let rotation = quat_from_to(actual, desired);
            pose2_model_space[first2].matrix3 = Mat3A::from_quat(rotation) * chain_start.matrix3;
            for w in c.joint_indices2.windows(2) {
                if w[1] != last2 {
                    pose2_model_space[w[1]] = pose2_model_space[w[0]] * pose2_local_space[w[1]];
                }
            }
        }

        for u in &self.unmapped {
            pose2_model_space[u.joint_idx] = match u.parent_joint_idx {
                Some(p) => {
                    debug_assert!(p < u.joint_idx, "joints must be ordered: parents first");
                    pose2_model_space[p] * pose2_local_space[u.joint_idx]
                }
                None => pose2_local_space[u.joint_idx],
            };
        }

        for l in &self.locked {
            if let Some(p) = l.parent_joint_idx {
                pose2_model_space[l.joint_idx].translation =
                    pose2_model_space[p].transform_point3a(l.translation);
            }
        }
    }

    /// Maps a model space pose of skeleton 2 back to skeleton 1 through the direct mappings
    /// only (every joint of skeleton 1 is expected to be mapped).
    pub fn map_reverse(&self, pose2_model_space: &[Affine3A], pose1_model_space: &mut [Affine3A]) {
        for m in &self.mappings {
            pose1_model_space[m.joint_idx1] = pose2_model_space[m.joint_idx2] * m.joint2_to_1;
        }
    }

    /// The joint of skeleton 2 that joint `joint1` of skeleton 1 maps to directly.
    pub fn mapped_joint_idx(&self, joint1: usize) -> Option<usize> {
        self.mappings
            .iter()
            .find(|m| m.joint_idx1 == joint1)
            .map(|m| m.joint_idx2)
    }

    /// True when joint `joint2` of skeleton 2 has a locked translation.
    pub fn is_joint_translation_locked(&self, joint2: usize) -> bool {
        self.locked.iter().any(|l| l.joint_idx == joint2)
    }

    pub fn mappings(&self) -> &[Mapping] {
        &self.mappings
    }

    pub fn chains(&self) -> &[Chain] {
        &self.chains
    }

    pub fn unmapped(&self) -> &[Unmapped] {
        &self.unmapped
    }

    pub fn locked_translations(&self) -> &[Locked] {
        &self.locked
    }
}

/// Walks from `end` up the parents, through joints that are not mapped, until `start`, a mapped
/// joint or the root; fills `chain` with `end`, the joints passed and `start`, and returns the
/// joint the walk stopped at.
fn walk_up<'a>(
    skeleton: &Skeleton,
    end: usize,
    start: usize,
    mapped: &[bool],
    chain: &'a mut Vec<usize>,
) -> (Option<usize>, &'a mut Vec<usize>) {
    chain.clear();
    let mut cur = Some(end);
    while let Some(c) = cur {
        chain.push(c);
        cur = skeleton.joint(c).parent_joint_index;
        if cur.is_none_or(|p| p == start || mapped[p]) {
            break;
        }
    }
    chain.push(start);
    (cur, chain)
}
