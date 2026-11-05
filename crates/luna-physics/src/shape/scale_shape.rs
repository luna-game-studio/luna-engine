//! Rescaling shapes whose children cannot take a scale as it is.

use std::sync::Arc;

use crate::constraints::util::quat_from_mat;
use crate::math::{Affine3A, Mat3A, Quat, Vec3A, is_close, is_near_zero};
use crate::shape::{
    DecoratedShape, OffsetCenterOfMassShape, RotatedTranslatedShape, ScaledShape, ShapeError,
    ShapeRef, ShapeResult, ShapeSettings, StaticCompoundShapeSettings,
};

/// A leaf shape placed in the space of the shape it came from.
#[derive(Clone, Debug)]
pub struct TransformedLeaf {
    pub shape: ShapeRef,
    /// Position of the leaf's center of mass.
    pub position_com: Vec3A,
    pub rotation: Quat,
    /// The valid scale closest to the leaf's part of the transform.
    pub scale: Vec3A,
}

/// Splits `shape` into its leaves placed by `com_transform` (which may scale and shear), going
/// through compounds and the rotated translated, scaled and offset center of mass decorators.
/// A leaf gets the rotation of its transform and, as its scale, the valid scale closest to the
/// rest of it.
pub fn transform_shape(shape: &ShapeRef, com_transform: &Affine3A, out: &mut Vec<TransformedLeaf>) {
    if let Some(compound) = shape.as_compound() {
        for child in compound.sub_shapes() {
            let child_transform = *com_transform
                * Affine3A::from_rotation_translation(
                    child.rotation(),
                    child.position_com().into(),
                );
            transform_shape(&child.shape, &child_transform, out);
        }
    } else if let Some(rt) = shape.downcast_ref::<RotatedTranslatedShape>() {
        let t = *com_transform * Affine3A::from_quat(rt.rotation());
        transform_shape(rt.inner_shape(), &t, out);
    } else if let Some(scaled) = shape.downcast_ref::<ScaledShape>() {
        let t = *com_transform * Affine3A::from_scale(scaled.scale().into());
        transform_shape(scaled.inner_shape(), &t, out);
    } else if let Some(offset) = shape.downcast_ref::<OffsetCenterOfMassShape>() {
        let t = crate::math::pre_translated(com_transform, -offset.offset());
        transform_shape(offset.inner_shape(), &t, out);
    } else {
        let (rotation, scale) = decompose(&com_transform.matrix3);
        out.push(TransformedLeaf {
            shape: shape.clone(),
            position_com: com_transform.translation,
            rotation,
            scale: shape.make_scale_valid(scale),
        });
    }
}

/// Splits `m` into a rotation and a scale with Gram-Schmidt (dropping any shear); a mirroring
/// matrix gets a negative Z scale.
fn decompose(m: &Mat3A) -> (Quat, Vec3A) {
    let x = m.x_axis;
    let x_dot_x = x.length_squared();
    let y = m.y_axis - (x.dot(m.y_axis) / x_dot_x) * x;
    let mut z = m.z_axis - (x.dot(m.z_axis) / x_dot_x) * x;
    let y_dot_y = y.length_squared();
    z -= (y.dot(z) / y_dot_y) * y;
    let mut scale = Vec3A::new(x_dot_x, y_dot_y, z.length_squared()).sqrt();
    if x.cross(y).dot(z) < 0.0 {
        scale.z = -scale.z;
    }
    let rotation = Mat3A::from_cols(x / scale.x, y / scale.y, z / scale.z);
    (quat_from_mat(&rotation), scale)
}

/// `shape` scaled by `scale`. A scale the shape can take wraps it in a [`ScaledShape`] (or
/// returns it as it is for a unit scale); otherwise the leaves are rebuilt as a static compound,
/// each with the valid scale closest to its part of the scale.
pub fn scale_shape(shape: &ShapeRef, scale: Vec3A) -> ShapeResult {
    if is_near_zero(scale, 1.0e-12) {
        return Err(ShapeError::new("Can't use zero scale!"));
    }
    if shape.is_valid_scale(scale) {
        return Ok(if is_close(scale, Vec3A::ONE, 1.0e-12) {
            shape.clone()
        } else {
            Arc::new(ScaledShape::new(shape.clone(), scale))
        });
    }
    let mut leaves = Vec::new();
    transform_shape(
        shape,
        &(Affine3A::from_scale(scale.into())
            * Affine3A::from_translation(shape.center_of_mass().into())),
        &mut leaves,
    );
    let mut compound = StaticCompoundShapeSettings::new();
    for leaf in leaves {
        let child: ShapeRef = if is_close(leaf.scale, Vec3A::ONE, 1.0e-12) {
            leaf.shape
        } else {
            Arc::new(ScaledShape::new(leaf.shape, leaf.scale))
        };
        let position = leaf.position_com - leaf.rotation * child.center_of_mass();
        compound.add_shape(position, leaf.rotation, child, 0);
    }
    compound.create()
}
