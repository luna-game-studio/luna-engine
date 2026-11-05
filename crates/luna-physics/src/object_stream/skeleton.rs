//! Skeletons, animations and ragdolls.

use std::sync::Arc;

use glam::{Quat, Vec3A};

use super::fields::required_ref;
use super::vehicle::Int;
use super::{ClassDecl, ObjectStreamError, OsClass, os_class};
use crate::constraints::{AnyConstraintSettings, PointConstraintSettings};
use crate::ragdoll::{AdditionalConstraint, RagdollPart, RagdollSettings};
use crate::skeleton::{AnimatedJoint, Joint, JointState, Keyframe, SkeletalAnimation, Skeleton};

pub(super) fn class_decls(out: &mut Vec<ClassDecl>) {
    out.extend([
        Joint::declaration(),
        Skeleton::declaration(),
        JointState::declaration(),
        Keyframe::declaration(),
        AnimatedJoint::declaration(),
        SkeletalAnimation::declaration(),
        RagdollPart::declaration(),
        AdditionalConstraint::declaration(),
        RagdollSettings::declaration(),
    ]);
}

os_class!(Joint = "Skeleton::Joint" {
    "mName": name,
    "mParentName": parent_name,
});

os_class!(Skeleton = "Skeleton" {
    "mJoints": joints,
} finish = |s| {
    s.calculate_parent_joint_indices();
    // Poses, mappers and ragdolls walk the joints parents first.
    if !s.are_joints_correctly_ordered() {
        return Err(ObjectStreamError::new("Skeleton joints are not ordered parents first"));
    }
    Ok(())
};);

required_ref!(Arc<Skeleton>);

os_class!(JointState = "SkeletalAnimation::JointState" {
    "mRotation": rotation,
    "mTranslation": translation,
} new = JointState { rotation: Quat::IDENTITY, translation: Vec3A::ZERO };);

os_class!(Keyframe = "SkeletalAnimation::Keyframe" [state] {
    "mTime": time,
});

os_class!(AnimatedJoint = "SkeletalAnimation::AnimatedJoint" {
    "mJointName": joint_name,
    "mKeyframes": keyframes,
});

os_class!(SkeletalAnimation = "SkeletalAnimation" {
    "mAnimatedJoints": animated_joints,
    "mIsLooping": is_looping,
} finish = |s| if s.is_valid() {
    Ok(())
} else {
    Err(ObjectStreamError::new("Invalid animation keys"))
};);

os_class!(RagdollPart = "RagdollSettings::Part" [body] {
    "mToParent": to_parent,
} new = RagdollPart { body: BodyCreationSettings::new_for_read(), to_parent: None };
finish = |s| s.body.validate().map_err(|e| ObjectStreamError::new(e.0)););

os_class!(AdditionalConstraint = "RagdollSettings::AdditionalConstraint" {
    "mBodyIdx": body_idx as Int,
    "mConstraint": constraint,
} new = AdditionalConstraint {
    body_idx: [0; 2],
    constraint: AnyConstraintSettings::Point(PointConstraintSettings::default()),
};);

os_class!(RagdollSettings = "RagdollSettings" {
    "mSkeleton": skeleton,
    "mParts": parts,
    "mAdditionalConstraints": additional_constraints,
} finish = |s| {
    // A constraint attaches a part to its parent, which comes before it.
    let joints = &s.skeleton.joints;
    let parent_before = |i: usize| {
        joints
            .get(i)
            .and_then(|j| j.parent_joint_index)
            .is_some_and(|p| p < i)
    };
    if (0..s.parts.len()).any(|i| s.parts[i].to_parent.is_some() && !parent_before(i)) {
        return Err(ObjectStreamError::new("Ragdoll constraint has no parent part"));
    }
    if s.additional_constraints
        .iter()
        .any(|c| c.body_idx.iter().any(|&b| b >= s.parts.len()) || c.body_idx[0] == c.body_idx[1])
    {
        return Err(ObjectStreamError::new("Ragdoll constraint needs two different parts in range"));
    }
    s.calculate_body_index_to_constraint_index();
    s.calculate_constraint_index_to_body_idx_pair();
    Ok(())
};);

use crate::body::BodyCreationSettings;
