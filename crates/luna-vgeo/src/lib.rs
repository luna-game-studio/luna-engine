//! Virtual geometry assets: the cluster LOD DAG format shared with the GPU, and its offline builder.

#[cfg(all(feature = "builder", not(target_arch = "wasm32")))]
pub mod builder;
mod cut;
mod format;
#[cfg(all(feature = "builder", not(target_arch = "wasm32")))]
pub mod obj;

pub use cut::select_cut;
pub use format::{
    VgBvhNode, VgCluster, VgError, VgGroup, VgMesh, VgQuantization, VgVertex, decode_oct_normal,
    encode_oct_normal,
};
