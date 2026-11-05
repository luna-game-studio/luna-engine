//! Skeletons, poses and keyframed animations, modeled on Jolt Physics: the joint hierarchy a
//! ragdoll is built on, a pose of it in local and model space, animations that sample into a pose,
//! and a mapper between a low detail (ragdoll) and a high detail (animation) skeleton.

pub mod mapper;

#[cfg(test)]
mod tests;

pub use mapper::SkeletonMapper;

use std::sync::Arc;

use crate::constraints::util::quat_from_mat;
use crate::math::{Affine3A, Quat, RVec3, Vec3A, Vec4, acos, normalized_perpendicular, sin};
use crate::serialize::{RestoreError, check};
use crate::stream::{StreamIn, StreamOut};

/// A joint: its name and its parent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Joint {
    pub name: String,
    /// Name of the parent joint, empty for a root.
    pub parent_name: String,
    /// Index of the parent joint, `None` for a root (or before
    /// [`Skeleton::calculate_parent_joint_indices`] when added by name).
    pub parent_joint_index: Option<usize>,
}

/// A joint hierarchy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Skeleton {
    pub joints: Vec<Joint>,
}

impl Skeleton {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn joint_count(&self) -> usize {
        self.joints.len()
    }

    pub fn joint(&self, index: usize) -> &Joint {
        &self.joints[index]
    }

    /// Adds a joint under `parent` (an index of an earlier joint) and returns its index.
    pub fn add_joint(&mut self, name: &str, parent: Option<usize>) -> usize {
        let parent_name = parent.map_or_else(String::new, |p| self.joints[p].name.clone());
        self.joints.push(Joint {
            name: name.into(),
            parent_name,
            parent_joint_index: parent,
        });
        self.joints.len() - 1
    }

    /// Adds a joint whose parent is known by name only (empty for a root); call
    /// [`calculate_parent_joint_indices`](Self::calculate_parent_joint_indices) once all are added.
    pub fn add_joint_named(&mut self, name: &str, parent_name: &str) -> usize {
        self.joints.push(Joint {
            name: name.into(),
            parent_name: parent_name.into(),
            parent_joint_index: None,
        });
        self.joints.len() - 1
    }

    /// Index of the first joint with this name.
    pub fn joint_index(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    /// Sets every joint's parent index from its parent name.
    pub fn calculate_parent_joint_indices(&mut self) {
        for i in 0..self.joints.len() {
            self.joints[i].parent_joint_index = self.joint_index(&self.joints[i].parent_name);
        }
    }

    /// True when every parent comes before its children, which poses, mappers and ragdolls
    /// rely on.
    pub fn are_joints_correctly_ordered(&self) -> bool {
        self.joints
            .iter()
            .enumerate()
            .all(|(i, j)| j.parent_joint_index.is_none_or(|p| p < i))
    }

    pub fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&(self.joints.len() as u32));
        for j in &self.joints {
            out.write(&j.name);
            out.write(&j.parent_joint_index.map_or(-1, |p| p as i32));
            out.write(&j.parent_name);
        }
    }

    /// Reads what [`save_binary_state`](Self::save_binary_state) wrote.
    pub fn restore_binary_state(inp: &mut dyn StreamIn) -> Result<Self, RestoreError> {
        let len: u32 = inp.read_value();
        let mut joints = Vec::new();
        for _ in 0..len {
            if inp.is_failed() {
                break;
            }
            let name: String = inp.read_value();
            let parent: i32 = inp.read_value();
            let parent_name: String = inp.read_value();
            joints.push(Joint {
                name,
                parent_name,
                parent_joint_index: usize::try_from(parent).ok(),
            });
        }
        if inp.is_failed() {
            return Err(RestoreError::new("Failed to read skeleton from stream"));
        }
        let skeleton = Self { joints };
        // Poses, mappers and ragdolls walk the joints parents first.
        check(
            skeleton.are_joints_correctly_ordered(),
            "skeleton joint order",
        )?;
        Ok(skeleton)
    }
}

/// The transform of a joint relative to its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointState {
    pub rotation: Quat,
    pub translation: Vec3A,
}

impl Default for JointState {
    fn default() -> Self {
        Self {
            rotation: Quat::IDENTITY,
            translation: Vec3A::ZERO,
        }
    }
}

impl JointState {
    pub fn from_matrix(m: &Affine3A) -> Self {
        Self {
            rotation: quat_from_mat(&m.matrix3),
            translation: m.translation,
        }
    }

    pub fn to_matrix(&self) -> Affine3A {
        Affine3A::from_rotation_translation(self.rotation, self.translation.into())
    }
}

/// A pose of a skeleton: joint states relative to their parents and joint matrices in model
/// space, plus a root offset that moves the whole model (kept apart so the matrices stay in
/// single precision).
#[derive(Clone, Debug)]
pub struct SkeletonPose {
    skeleton: Arc<Skeleton>,
    root_offset: RVec3,
    /// Local space joint states (relative to the parent joint).
    pub joints: Vec<JointState>,
    /// Model space joint matrices.
    pub joint_matrices: Vec<Affine3A>,
}

impl SkeletonPose {
    /// The identity pose of `skeleton`.
    pub fn new(skeleton: Arc<Skeleton>) -> Self {
        let n = skeleton.joint_count();
        Self {
            skeleton,
            root_offset: RVec3::ZERO,
            joints: vec![JointState::default(); n],
            joint_matrices: vec![Affine3A::IDENTITY; n],
        }
    }

    pub fn skeleton(&self) -> &Arc<Skeleton> {
        &self.skeleton
    }

    pub fn root_offset(&self) -> RVec3 {
        self.root_offset
    }

    pub fn set_root_offset(&mut self, offset: RVec3) {
        self.root_offset = offset;
    }

    pub fn joint_count(&self) -> usize {
        self.joints.len()
    }

    /// Joint states to model space matrices (parents must come before their children).
    pub fn calculate_joint_matrices(&mut self) {
        for i in 0..self.joints.len() {
            let local = self.joints[i].to_matrix();
            self.joint_matrices[i] = match self.skeleton.joint(i).parent_joint_index {
                Some(p) => {
                    debug_assert!(p < i, "joints must be ordered: parents first");
                    self.joint_matrices[p] * local
                }
                None => local,
            };
        }
    }

    /// Model space matrices back to joint states.
    pub fn calculate_joint_states(&mut self) {
        for i in 0..self.joints.len() {
            let local = match self.skeleton.joint(i).parent_joint_index {
                Some(p) => self.joint_matrices[p].inverse() * self.joint_matrices[i],
                None => self.joint_matrices[i],
            };
            self.joints[i] = JointState::from_matrix(&local);
        }
    }

    /// The joint states as matrices (`out` has one entry per joint).
    pub fn calculate_local_space_joint_matrices(&self, out: &mut [Affine3A]) {
        for (o, j) in out.iter_mut().zip(&self.joints) {
            *o = j.to_matrix();
        }
    }
}

/// A joint state at a point in time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Keyframe {
    /// Seconds from the start of the animation.
    pub time: f32,
    pub state: JointState,
}

/// The keyframes of one joint, sorted by time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimatedJoint {
    pub joint_name: String,
    pub keyframes: Vec<Keyframe>,
}

/// A keyframed animation of joints by name.
#[derive(Clone, Debug, PartialEq)]
pub struct SkeletalAnimation {
    pub animated_joints: Vec<AnimatedJoint>,
    /// A looping animation starts over after its duration.
    pub is_looping: bool,
}

impl Default for SkeletalAnimation {
    fn default() -> Self {
        Self {
            animated_joints: Vec::new(),
            is_looping: true,
        }
    }
}

impl SkeletalAnimation {
    /// Time of the last keyframe of the first joint.
    pub fn duration(&self) -> f32 {
        self.animated_joints
            .first()
            .and_then(|j| j.keyframes.last())
            .map_or(0.0, |k| k.time)
    }

    /// Scales every keyframe translation (to fit the animation to a bigger or smaller model).
    pub fn scale_joints(&mut self, scale: f32) {
        for k in self
            .animated_joints
            .iter_mut()
            .flat_map(|j| &mut j.keyframes)
        {
            k.state.translation *= scale;
        }
    }

    /// True when the animation can be sampled: every animated joint has keys, at finite times
    /// in order, with finite states.
    pub fn is_valid(&self) -> bool {
        self.animated_joints.iter().all(|j| {
            !j.keyframes.is_empty()
                && j.keyframes.windows(2).all(|k| k[0].time <= k[1].time)
                && j.keyframes.iter().all(|k| {
                    k.time.is_finite()
                        && k.state.rotation.is_finite()
                        && k.state.translation.is_finite()
                })
        })
    }

    /// Writes the joint states at `time` (>= 0) into `pose`; joints the pose's skeleton does not
    /// have are skipped. Before the first key the first key is used, after the last the last.
    pub fn sample(&self, time: f32, pose: &mut SkeletonPose) {
        debug_assert!(time >= 0.0);
        let duration = self.duration();
        let time = if duration > 0.0 && self.is_looping {
            time % duration
        } else {
            time
        };
        for aj in &self.animated_joints {
            let Some(index) = pose.skeleton.joint_index(&aj.joint_name) else {
                continue;
            };
            let keys = &aj.keyframes;
            // First key at or after `time`.
            let high = keys.partition_point(|k| k.time < time);
            pose.joints[index] = if high == 0 {
                keys[0].state
            } else if high == keys.len() {
                keys[high - 1].state
            } else {
                let (s1, s2) = (&keys[high - 1], &keys[high]);
                let fraction = (time - s1.time) / (s2.time - s1.time);
                JointState {
                    translation: (1.0 - fraction) * s1.state.translation
                        + fraction * s2.state.translation,
                    rotation: slerp(s1.state.rotation, s2.state.rotation, fraction),
                }
            };
        }
    }

    pub fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&(self.animated_joints.len() as u32));
        for j in &self.animated_joints {
            out.write(&j.joint_name);
            out.write(&(j.keyframes.len() as u32));
            for k in &j.keyframes {
                out.write(&k.time);
                out.write(&k.state.rotation);
                out.write(&k.state.translation);
            }
        }
        out.write(&self.is_looping);
    }

    /// Reads what [`save_binary_state`](Self::save_binary_state) wrote.
    pub fn restore_binary_state(inp: &mut dyn StreamIn) -> Result<Self, RestoreError> {
        let mut animation = Self::default();
        let len: u32 = inp.read_value();
        for _ in 0..len {
            if inp.is_failed() {
                break;
            }
            let mut joint = AnimatedJoint {
                joint_name: inp.read_value(),
                ..Default::default()
            };
            let keys: u32 = inp.read_value();
            for _ in 0..keys {
                if inp.is_failed() {
                    break;
                }
                let mut k = Keyframe::default();
                inp.read(&mut k.time);
                inp.read(&mut k.state.rotation);
                inp.read(&mut k.state.translation);
                joint.keyframes.push(k);
            }
            animation.animated_joints.push(joint);
        }
        inp.read(&mut animation.is_looping);
        if inp.is_failed() {
            return Err(RestoreError::new("Failed to read animation from stream"));
        }
        check(animation.is_valid(), "animation keys")?;
        Ok(animation)
    }
}

/// Spherical interpolation along the shortest arc, linear when the rotations are nearly equal;
/// the result is normalized.
pub(crate) fn slerp(a: Quat, b: Quat, fraction: f32) -> Quat {
    let mut sign = 1.0;
    let mut cos_omega = a.dot(b);
    if cos_omega < 0.0 {
        cos_omega = -cos_omega;
        sign = -1.0;
    }
    let (scale0, scale1) = if 1.0 - cos_omega > 1.0e-4 {
        let omega = acos(cos_omega);
        let sin_omega = sin(omega);
        (
            sin((1.0 - fraction) * omega) / sin_omega,
            sign * sin(fraction * omega) / sin_omega,
        )
    } else {
        (1.0 - fraction, sign * fraction)
    };
    Quat::from_vec4(scale0 * Vec4::from(a) + scale1 * Vec4::from(b)).normalize()
}

/// The shortest rotation that turns direction `from` onto `to` (identity when either is zero).
pub(crate) fn quat_from_to(from: Vec3A, to: Vec3A) -> Quat {
    let len = (from.length_squared() * to.length_squared()).sqrt();
    let w = len + from.dot(to);
    if w == 0.0 {
        if len == 0.0 {
            return Quat::IDENTITY;
        }
        // Opposite directions: any 180 degree turn around a perpendicular axis.
        let p = normalized_perpendicular(from);
        return Quat::from_xyzw(p.x, p.y, p.z, 0.0);
    }
    let v = from.cross(to);
    Quat::from_xyzw(v.x, v.y, v.z, w).normalize()
}
