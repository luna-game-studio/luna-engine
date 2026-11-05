use crate::VgMesh;

/// Returns, in cluster order, the clusters a GPU draws for one view: those whose group's
/// simplification error is perceptible while their own error is not.
///
/// `imperceptible(lod_sphere, error)` says whether a mesh-space `error` at `lod_sphere` projects
/// to at most the screen-space threshold. The cut is unique when that projection grows with the
/// error and the sphere radius, which the DAG's monotonic errors and nested spheres guarantee for
/// a perspective projection. This is the CPU reference for the GPU culling pass.
pub fn select_cut(mesh: &VgMesh, mut imperceptible: impl FnMut([f32; 4], f32) -> bool) -> Vec<u32> {
    (0..mesh.clusters.len() as u32)
        .filter(|&i| {
            let c = &mesh.clusters[i as usize];
            let parent_sphere = mesh.groups[c.group as usize].lod_sphere;
            !imperceptible(parent_sphere, c.parent_error)
                && imperceptible(c.self_lod_sphere, c.self_error)
        })
        .collect()
}
