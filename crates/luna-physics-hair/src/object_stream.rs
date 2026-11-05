//! Hair settings in object streams, with Jolt's class names and attributes. Only the attributes
//! Jolt streams are written: what `init` computes is computed again after reading.

use glam::{UVec4, Vec3};
use luna_physics::object_stream::{
    Codec, Float4, OsField, ReadContext, Result, TypeDecl, Value, WriteContext, register_class,
};

use crate::{
    Gradient, HairSettings, Material, RStrand, RVertex, SStrand, SVertex, SVertexInfluence,
    SkinPoint, SkinWeight,
};

/// Makes object streams know [`HairSettings`] and the classes it contains.
pub fn register_object_stream_types() {
    register_class::<SkinWeight>();
    register_class::<SkinPoint>();
    register_class::<SVertexInfluence>();
    register_class::<RVertex>();
    register_class::<SVertex>();
    register_class::<RStrand>();
    register_class::<SStrand>();
    register_class::<Gradient>();
    register_class::<Material>();
    register_class::<ScalpTriangle>();
    register_class::<HairSettings>();
}

luna_physics::os_class!(SkinWeight = "HairSettings::SkinWeight" {
    "mJointIdx": joint_idx,
    "mWeight": weight,
});

luna_physics::os_class!(SkinPoint = "HairSettings::SkinPoint" {
    "mTriangleIndex": triangle_index,
    "mU": u,
    "mV": v,
});

luna_physics::os_class!(SVertexInfluence = "HairSettings::SVertexInfluence" {
    "mVertexIndex": vertex_index,
    "mRelativePosition": relative_position,
    "mWeight": weight,
});

luna_physics::os_class!(RVertex = "HairSettings::RVertex" {
    "mPosition": position,
    "mInfluences": influences,
});

luna_physics::os_class!(SVertex = "HairSettings::SVertex" {
    "mPosition": position,
    "mInvMass": inv_mass,
});

luna_physics::os_class!(RStrand = "HairSettings::RStrand" {
    "mStartVtx": start_vtx,
    "mEndVtx": end_vtx,
});

// Jolt's SStrand derives from RStrand, whose attributes come first.
luna_physics::os_class!(SStrand = "HairSettings::SStrand" {
    "mStartVtx": start_vtx,
    "mEndVtx": end_vtx,
    "mMaterialIndex": material_index,
});

luna_physics::os_class!(Gradient = "HairSettings::Gradient" {
    "mMin": min,
    "mMax": max,
    "mMinFraction": min_fraction,
    "mMaxFraction": max_fraction,
});

luna_physics::os_class!(Material = "HairSettings::Material" {
    "mEnableCollision": enable_collision,
    "mEnableLRA": enable_lra,
    "mLinearDamping": linear_damping,
    "mAngularDamping": angular_damping,
    "mMaxLinearVelocity": max_linear_velocity,
    "mMaxAngularVelocity": max_angular_velocity,
    "mGravityFactor": gravity_factor,
    "mFriction": friction,
    "mBendCompliance": bend_compliance,
    "mBendComplianceMultiplier": bend_compliance_multiplier as Float4,
    "mStretchCompliance": stretch_compliance,
    "mInertiaMultiplier": inertia_multiplier,
    "mHairRadius": hair_radius,
    "mWorldTransformInfluence": world_transform_influence,
    "mGridVelocityFactor": grid_velocity_factor,
    "mGridDensityForceFactor": grid_density_force_factor,
    "mGlobalPose": global_pose,
    "mSkinGlobalPose": skin_global_pose,
    "mSimulationStrandsFraction": simulation_strands_fraction,
    "mGravityPreloadFactor": gravity_preload_factor,
});

/// A scalp triangle as Jolt's `IndexedTriangleNoMaterial`.
#[derive(Default)]
struct ScalpTriangle {
    idx: [u32; 3],
}

luna_physics::os_class!(ScalpTriangle = "IndexedTriangleNoMaterial" {
    "mIdx": idx,
});

struct ScalpTriangles;

impl Codec<Vec<[u32; 3]>> for ScalpTriangles {
    fn decl() -> TypeDecl {
        Vec::<ScalpTriangle>::decl()
    }
    fn write(t: &Vec<[u32; 3]>, w: &mut WriteContext) -> Value {
        let t: Vec<ScalpTriangle> = t.iter().map(|&idx| ScalpTriangle { idx }).collect();
        t.write(w)
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Vec<[u32; 3]>> {
        Ok(Vec::<ScalpTriangle>::read(v, r)?
            .into_iter()
            .map(|t| t.idx)
            .collect())
    }
}

/// Grid cells per axis as Jolt's `UVec4` (W unused).
struct GridSize;

impl Codec<[u32; 3]> for GridSize {
    fn decl() -> TypeDecl {
        UVec4::decl()
    }
    fn write(s: &[u32; 3], w: &mut WriteContext) -> Value {
        UVec4::new(s[0], s[1], s[2], 0).write(w)
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<[u32; 3]> {
        Ok(UVec4::read(v, r)?.truncate().to_array())
    }
}

/// A [`Vec3`] as Jolt's `Vec3` (the field type is `Float3` otherwise).
struct AsVec3;

impl Codec<Vec3> for AsVec3 {
    fn decl() -> TypeDecl {
        glam::Vec3A::decl()
    }
    fn write(v: &Vec3, w: &mut WriteContext) -> Value {
        glam::Vec3A::from(*v).write(w)
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Vec3> {
        Ok(glam::Vec3A::read(v, r)?.into())
    }
}

luna_physics::os_class!(HairSettings = "HairSettings" {
    "mSimVertices": sim_vertices,
    "mSimStrands": sim_strands,
    "mRenderVertices": render_vertices,
    "mRenderStrands": render_strands,
    "mScalpVertices": scalp_vertices,
    "mScalpTriangles": scalp_triangles as ScalpTriangles,
    "mScalpInverseBindPose": scalp_inverse_bind_pose,
    "mScalpSkinWeights": scalp_skin_weights,
    "mScalpNumSkinWeightsPerVertex": scalp_num_skin_weights_per_vertex,
    "mNumIterationsPerSecond": num_iterations_per_second,
    "mMaxDeltaTime": max_delta_time,
    "mGridSize": grid_size as GridSize,
    "mSimulationBoundsPadding": simulation_bounds_padding as AsVec3,
    "mInitialGravity": initial_gravity as AsVec3,
    "mMaterials": materials,
} finish = |s| if s.is_valid_input() {
    Ok(())
} else {
    Err(luna_physics::object_stream::ObjectStreamError::new("Invalid hair settings"))
};);
