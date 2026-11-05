//! Drawing skeleton poses.

use super::{Color, DebugRenderer};
use crate::math::{Affine3A, to_rvec3, to_vec3a};
use crate::skeleton::SkeletonPose;

/// What [`SkeletonPose::draw`] draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SkeletonPoseDrawSettings {
    /// A green line from each joint to its parent.
    pub draw_joints: bool,
    /// The axes of every joint.
    pub draw_joint_orientations: bool,
    pub draw_joint_names: bool,
}

impl Default for SkeletonPoseDrawSettings {
    fn default() -> Self {
        Self {
            draw_joints: true,
            draw_joint_orientations: true,
            draw_joint_names: false,
        }
    }
}

impl SkeletonPose {
    /// Draws the pose's model space joint matrices placed by `offset` (and the root offset).
    pub fn draw(
        &self,
        settings: &SkeletonPoseDrawSettings,
        r: &mut dyn DebugRenderer,
        offset: &Affine3A,
    ) {
        let offset = *offset * Affine3A::from_translation(to_vec3a(self.root_offset()).into());
        let skeleton = self.skeleton();
        for (b, m) in self.joint_matrices.iter().enumerate() {
            let joint = offset * *m;
            let at = to_rvec3(joint.translation);
            let j = skeleton.joint(b);
            if settings.draw_joints
                && let Some(p) = j.parent_joint_index
            {
                let parent = to_rvec3(offset.transform_point3a(self.joint_matrices[p].translation));
                r.draw_line(parent, at, Color::GREEN);
            }
            if settings.draw_joint_orientations {
                r.draw_coordinate_system(&joint, 0.05);
            }
            if settings.draw_joint_names {
                r.draw_text_3d(at, &j.name, Color::WHITE, 0.05);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debug::DebugRendererRecorder;
    use crate::math::{Quat, RVec3, Vec3A};
    use crate::skeleton::Skeleton;
    use std::sync::Arc;

    /// A chain root -> mid -> tip, each joint one meter along X from its parent.
    fn chain() -> SkeletonPose {
        let mut s = Skeleton::new();
        let root = s.add_joint("root", None);
        let mid = s.add_joint("mid", Some(root));
        s.add_joint("tip", Some(mid));
        let mut pose = SkeletonPose::new(Arc::new(s));
        for j in &mut pose.joints[1..] {
            j.translation = Vec3A::X;
        }
        pose.calculate_joint_matrices();
        pose
    }

    #[test]
    fn three_joints_draw_two_bones_between_their_world_positions() {
        let pose = chain();
        let settings = SkeletonPoseDrawSettings {
            draw_joints: true,
            draw_joint_orientations: false,
            draw_joint_names: true,
        };
        let mut rec = DebugRendererRecorder::new(Vec::new());
        let offset = Affine3A::from_rotation_translation(
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            glam::Vec3::new(0.0, 0.0, 3.0),
        );
        pose.draw(&settings, &mut rec, &offset);
        let f = rec.current_frame();
        assert_eq!(f.lines.len(), 2);
        // Rotated a quarter turn about Z, the chain points along +Y from (0, 0, 3).
        let p = |y: f32| RVec3::new(0.0, y as _, 3.0);
        for (line, (from, to)) in f.lines.iter().zip([(p(0.0), p(1.0)), (p(1.0), p(2.0))]) {
            assert!((line.from - from).length() < 1e-5 && (line.to - to).length() < 1e-5);
            assert_eq!(line.color, Color::GREEN);
        }
        let names: Vec<_> = f.texts.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(names, ["root", "mid", "tip"]);
        assert!((f.texts[2].position - p(2.0)).length() < 1e-5);
    }

    #[test]
    fn the_root_offset_moves_the_whole_pose_and_orientations_draw_three_arrows_per_joint() {
        let mut pose = chain();
        pose.set_root_offset(RVec3::new(0.0, 5.0, 0.0));
        let mut rec = DebugRendererRecorder::new(Vec::new());
        pose.draw(
            &SkeletonPoseDrawSettings::default(),
            &mut rec,
            &Affine3A::IDENTITY,
        );
        let f = rec.current_frame();
        // Two bones, and per joint three axes of an arrow (3 lines each).
        assert_eq!(f.lines.len(), 2 + 3 * 9);
        // The root draws its axes first, then the first bone.
        assert_eq!(f.lines[9].from, RVec3::new(0.0, 5.0, 0.0));
        assert_eq!(f.lines[9].to, RVec3::new(1.0, 5.0, 0.0));
    }
}
