//! A debug renderer for backends that only draw lines, triangles and text.

use std::sync::Arc;

use super::{
    Batch, CastShadow, Color, CullMode, DebugGeometryCache, DebugRenderer, DebugTriangle,
    DebugVertex, DrawMode, GeometryRef, is_outside,
};
use crate::geometry::{AABox, Plane};
use crate::math::{Affine3A, RVec3, Vec3A, to_rvec3, to_vec3a};

/// What [`DebugRendererSimple`] draws with.
pub trait SimpleRenderer {
    fn draw_line(&mut self, from: RVec3, to: RVec3, color: Color);

    /// Draws the outline by default; override to draw solid triangles.
    fn draw_triangle(
        &mut self,
        v1: RVec3,
        v2: RVec3,
        v3: RVec3,
        color: Color,
        _cast_shadow: CastShadow,
    ) {
        self.draw_line(v1, v2, color);
        self.draw_line(v2, v3, color);
        self.draw_line(v3, v1, color);
    }

    fn draw_text_3d(&mut self, position: RVec3, text: &str, color: Color, height: f32);
}

/// Keeps batches as triangle lists and draws a geometry by sending its triangles, placed and
/// colored, to the backend: triangles when solid, their edges when wireframe. The level of
/// detail follows the camera position once one is set, and geometry entirely outside the view
/// planes is skipped.
pub struct DebugRendererSimple<R: SimpleRenderer> {
    pub backend: R,
    camera: Option<RVec3>,
    view_planes: Vec<Plane>,
    cache: DebugGeometryCache,
}

/// A batch of [`DebugRendererSimple`].
struct TriangleList(Vec<DebugTriangle>);

impl<R: SimpleRenderer> DebugRendererSimple<R> {
    pub fn new(backend: R) -> Self {
        Self {
            backend,
            camera: None,
            view_planes: Vec::new(),
            cache: DebugGeometryCache::new(),
        }
    }

    /// The camera position levels of detail are chosen for; until set, the most detailed is drawn.
    pub fn set_camera_pos(&mut self, position: RVec3) {
        self.camera = Some(position);
    }

    /// Planes (normals pointing into the visible volume) geometry must not lie entirely behind;
    /// empty draws everything.
    pub fn set_view_planes(&mut self, planes: &[Plane]) {
        self.view_planes = planes.to_vec();
    }
}

impl<R: SimpleRenderer + Default> Default for DebugRendererSimple<R> {
    fn default() -> Self {
        Self::new(R::default())
    }
}

impl<R: SimpleRenderer> DebugRenderer for DebugRendererSimple<R> {
    fn draw_line(&mut self, from: RVec3, to: RVec3, color: Color) {
        self.backend.draw_line(from, to, color);
    }

    fn draw_triangle(
        &mut self,
        v1: RVec3,
        v2: RVec3,
        v3: RVec3,
        color: Color,
        cast_shadow: CastShadow,
    ) {
        self.backend.draw_triangle(v1, v2, v3, color, cast_shadow);
    }

    fn create_triangle_batch(&mut self, triangles: &[DebugTriangle]) -> Batch {
        Arc::new(TriangleList(triangles.to_vec()))
    }

    fn create_triangle_batch_indexed(
        &mut self,
        vertices: &[DebugVertex],
        indices: &[u32],
    ) -> Batch {
        let triangles = indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| DebugTriangle {
                v: t.map(|i| vertices[i as usize]),
            })
            .collect();
        Arc::new(TriangleList(triangles))
    }

    fn draw_geometry(
        &mut self,
        model: &Affine3A,
        world_bounds: &AABox,
        lod_scale_sq: f32,
        color: Color,
        geometry: &GeometryRef,
        _cull: CullMode,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        if is_outside(world_bounds, &self.view_planes) {
            return;
        }
        let lod = match self.camera {
            Some(camera) => geometry.lod(to_vec3a(camera), world_bounds, lod_scale_sq),
            None => &geometry.lods[0],
        };
        let Some(TriangleList(triangles)) = lod.batch.downcast_ref::<TriangleList>() else {
            return;
        };
        for t in triangles {
            let [v0, v1, v2] =
                t.v.map(|v| to_rvec3(model.transform_point3a(Vec3A::from(v.position))));
            let c = color * t.v[0].color;
            match mode {
                DrawMode::Wireframe => {
                    self.backend.draw_line(v0, v1, c);
                    self.backend.draw_line(v1, v2, c);
                    self.backend.draw_line(v2, v0, c);
                }
                DrawMode::Solid => self.backend.draw_triangle(v0, v1, v2, c, cast_shadow),
            }
        }
    }

    fn draw_text_3d(&mut self, position: RVec3, text: &str, color: Color, height: f32) {
        self.backend.draw_text_3d(position, text, color, height);
    }

    fn geometry_cache(&mut self) -> &mut DebugGeometryCache {
        &mut self.cache
    }
}
