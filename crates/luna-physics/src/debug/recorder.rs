//! Recording debug draw calls into a byte stream, and playing them back on another renderer.
//!
//! The stream is a sequence of commands, each a `u8` followed by its data (little endian):
//! `CREATE_BATCH` (id, triangles), `CREATE_BATCH_INDEXED` (id, vertices, indices),
//! `CREATE_GEOMETRY` (id, bounds, LODs as distance and batch id) and `END_FRAME` (the frame's
//! lines, triangles, texts and geometry draws). Batches and geometries are written once, when
//! first created or drawn; frames refer to them by id.

use std::collections::HashMap;
use std::sync::Arc;

use super::{
    Batch, CastShadow, Color, CullMode, DebugGeometryCache, DebugRenderer, DebugTriangle,
    DebugVertex, DrawMode, Geometry, GeometryRef, Lod,
};
use crate::geometry::AABox;
use crate::math::{Affine3A, RVec3, Vec2, Vec3A};
use crate::stream::{StreamIn, StreamOut, StreamValue};

const CREATE_BATCH: u8 = 0;
const CREATE_BATCH_INDEXED: u8 = 1;
const CREATE_GEOMETRY: u8 = 2;
const END_FRAME: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineBlob {
    pub from: RVec3,
    pub to: RVec3,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriangleBlob {
    pub v: [RVec3; 3],
    pub color: Color,
    pub cast_shadow: CastShadow,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextBlob {
    pub position: RVec3,
    pub text: String,
    pub color: Color,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeometryBlob {
    pub model: Affine3A,
    pub color: Color,
    pub geometry_id: u32,
    pub cull: CullMode,
    pub cast_shadow: CastShadow,
    pub mode: DrawMode,
}

/// Everything drawn in one frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordedFrame {
    pub lines: Vec<LineBlob>,
    pub triangles: Vec<TriangleBlob>,
    pub texts: Vec<TextBlob>,
    pub geometries: Vec<GeometryBlob>,
}

/// A batch of the recorder: its id in the stream (0 for an empty batch).
struct RecordedBatch(u32);

/// A [`DebugRenderer`] that writes what is drawn to a stream; call
/// [`end_frame`](Self::end_frame) after each frame.
pub struct DebugRendererRecorder<W: StreamOut> {
    stream: W,
    next_batch_id: u32,
    next_geometry_id: u32,
    /// Geometries already written, by address; the entry keeps the geometry alive so the
    /// address stays its own.
    geometries: HashMap<usize, (u32, GeometryRef)>,
    frame: RecordedFrame,
    cache: DebugGeometryCache,
}

impl<W: StreamOut> DebugRendererRecorder<W> {
    pub fn new(stream: W) -> Self {
        Self {
            stream,
            next_batch_id: 1,
            next_geometry_id: 1,
            geometries: HashMap::new(),
            frame: RecordedFrame::default(),
            cache: DebugGeometryCache::new(),
        }
    }

    /// What was drawn since the last [`end_frame`](Self::end_frame).
    pub fn current_frame(&self) -> &RecordedFrame {
        &self.frame
    }

    pub fn stream(&self) -> &W {
        &self.stream
    }

    pub fn into_stream(self) -> W {
        self.stream
    }

    /// Writes the frame to the stream and starts the next one.
    pub fn end_frame(&mut self) {
        let frame = std::mem::take(&mut self.frame);
        let out: &mut dyn StreamOut = &mut self.stream;
        out.write(&END_FRAME);
        out.write(&(frame.lines.len() as u32));
        for l in &frame.lines {
            out.write(&l.from);
            out.write(&l.to);
            l.color.write_to(out);
        }
        out.write(&(frame.triangles.len() as u32));
        for t in &frame.triangles {
            out.write(&t.v);
            t.color.write_to(out);
            out.write(&(t.cast_shadow as u8));
        }
        out.write(&(frame.texts.len() as u32));
        for t in &frame.texts {
            out.write(&t.position);
            out.write(&t.text);
            t.color.write_to(out);
            out.write(&t.height);
        }
        out.write(&(frame.geometries.len() as u32));
        for g in &frame.geometries {
            write_affine(out, &g.model);
            g.color.write_to(out);
            out.write(&g.geometry_id);
            out.write(&[g.cull as u8, g.cast_shadow as u8, g.mode as u8]);
        }
    }

    fn batch_id(&mut self) -> u32 {
        let id = self.next_batch_id;
        self.next_batch_id += 1;
        id
    }
}

impl<W: StreamOut> DebugRenderer for DebugRendererRecorder<W> {
    fn draw_line(&mut self, from: RVec3, to: RVec3, color: Color) {
        self.frame.lines.push(LineBlob { from, to, color });
    }

    fn draw_triangle(
        &mut self,
        v1: RVec3,
        v2: RVec3,
        v3: RVec3,
        color: Color,
        cast_shadow: CastShadow,
    ) {
        self.frame.triangles.push(TriangleBlob {
            v: [v1, v2, v3],
            color,
            cast_shadow,
        });
    }

    fn create_triangle_batch(&mut self, triangles: &[DebugTriangle]) -> Batch {
        if triangles.is_empty() {
            return Arc::new(RecordedBatch(0));
        }
        let id = self.batch_id();
        let out: &mut dyn StreamOut = &mut self.stream;
        out.write(&CREATE_BATCH);
        out.write(&id);
        out.write(&(triangles.len() as u32));
        for t in triangles {
            t.v.iter().for_each(|v| v.write_to(out));
        }
        Arc::new(RecordedBatch(id))
    }

    fn create_triangle_batch_indexed(
        &mut self,
        vertices: &[DebugVertex],
        indices: &[u32],
    ) -> Batch {
        if vertices.is_empty() || indices.is_empty() {
            return Arc::new(RecordedBatch(0));
        }
        let id = self.batch_id();
        let out: &mut dyn StreamOut = &mut self.stream;
        out.write(&CREATE_BATCH_INDEXED);
        out.write(&id);
        out.write(&(vertices.len() as u32));
        vertices.iter().for_each(|v| v.write_to(out));
        out.write(&(indices.len() as u32));
        indices.iter().for_each(|i| out.write(i));
        Arc::new(RecordedBatch(id))
    }

    fn draw_geometry(
        &mut self,
        model: &Affine3A,
        _world_bounds: &AABox,
        _lod_scale_sq: f32,
        color: Color,
        geometry: &GeometryRef,
        cull: CullMode,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let key = Arc::as_ptr(geometry) as usize;
        let geometry_id = match self.geometries.get(&key) {
            Some(&(id, _)) => id,
            None => {
                let id = self.next_geometry_id;
                self.next_geometry_id += 1;
                let out: &mut dyn StreamOut = &mut self.stream;
                out.write(&CREATE_GEOMETRY);
                out.write(&id);
                out.write(&geometry.bounds.min);
                out.write(&geometry.bounds.max);
                out.write(&(geometry.lods.len() as u32));
                for lod in &geometry.lods {
                    out.write(&lod.distance);
                    let batch = lod.batch.downcast_ref::<RecordedBatch>().map_or(0, |b| b.0);
                    out.write(&batch);
                }
                self.geometries.insert(key, (id, geometry.clone()));
                id
            }
        };
        self.frame.geometries.push(GeometryBlob {
            model: *model,
            color,
            geometry_id,
            cull,
            cast_shadow,
            mode,
        });
    }

    fn draw_text_3d(&mut self, position: RVec3, text: &str, color: Color, height: f32) {
        self.frame.texts.push(TextBlob {
            position,
            text: text.to_owned(),
            color,
            height,
        });
    }

    fn geometry_cache(&mut self) -> &mut DebugGeometryCache {
        &mut self.cache
    }
}

/// Frames parsed from a recorded stream, drawn again on any [`DebugRenderer`].
#[derive(Default)]
pub struct DebugRendererPlayback {
    batches: HashMap<u32, Batch>,
    geometries: HashMap<u32, GeometryRef>,
    frames: Vec<RecordedFrame>,
}

/// Why a recorded stream could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackError(pub String);

impl std::fmt::Display for PlaybackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlaybackError {}

impl DebugRendererPlayback {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads every command of `inp`, creating its batches on `renderer`. Frames parsed before
    /// an error are kept.
    pub fn parse(
        &mut self,
        renderer: &mut dyn DebugRenderer,
        inp: &mut dyn StreamIn,
    ) -> Result<(), PlaybackError> {
        let fail = |what: &str| Err(PlaybackError(format!("truncated stream in {what}")));
        while !inp.is_eof() {
            let command: u8 = inp.read_value();
            if inp.is_failed() {
                return fail("command");
            }
            match command {
                CREATE_BATCH => {
                    let id: u32 = inp.read_value();
                    let count: u32 = inp.read_value();
                    let mut triangles = Vec::new();
                    for _ in 0..count {
                        let mut t = DebugTriangle::default();
                        t.v.iter_mut().for_each(|v| v.read_from(inp));
                        if inp.is_failed() {
                            return fail("a batch");
                        }
                        triangles.push(t);
                    }
                    self.batches
                        .insert(id, renderer.create_triangle_batch(&triangles));
                }
                CREATE_BATCH_INDEXED => {
                    let id: u32 = inp.read_value();
                    let vertices: Vec<DebugVertex> = inp.read_value();
                    let indices: Vec<u32> = inp.read_value();
                    if inp.is_failed() {
                        return fail("an indexed batch");
                    }
                    if let Some(&bad) = indices.iter().find(|&&i| i as usize >= vertices.len()) {
                        return Err(PlaybackError(format!(
                            "batch {id} uses vertex {bad} of {}",
                            vertices.len()
                        )));
                    }
                    self.batches.insert(
                        id,
                        renderer.create_triangle_batch_indexed(&vertices, &indices),
                    );
                }
                CREATE_GEOMETRY => {
                    let id: u32 = inp.read_value();
                    let min: Vec3A = inp.read_value();
                    let max: Vec3A = inp.read_value();
                    let mut geometry = Geometry::new(AABox::new(min, max));
                    let count: u32 = inp.read_value();
                    for _ in 0..count {
                        let distance: f32 = inp.read_value();
                        let batch_id: u32 = inp.read_value();
                        if inp.is_failed() {
                            return fail("a geometry");
                        }
                        // An empty batch (id 0) was never written; any renderer's empty batch
                        // draws nothing.
                        let batch = match self.batches.get(&batch_id) {
                            Some(b) => b.clone(),
                            None if batch_id == 0 => renderer.create_triangle_batch(&[]),
                            None => {
                                return Err(PlaybackError(format!(
                                    "geometry {id} uses unknown batch {batch_id}"
                                )));
                            }
                        };
                        geometry.lods.push(Lod { batch, distance });
                    }
                    if inp.is_failed() || geometry.lods.is_empty() {
                        return fail("a geometry");
                    }
                    self.geometries.insert(id, Arc::new(geometry));
                }
                END_FRAME => {
                    let frame = read_frame(inp);
                    if inp.is_failed() {
                        return fail("a frame");
                    }
                    if let Some(g) = frame
                        .geometries
                        .iter()
                        .find(|g| !self.geometries.contains_key(&g.geometry_id))
                    {
                        return Err(PlaybackError(format!(
                            "a frame draws unknown geometry {}",
                            g.geometry_id
                        )));
                    }
                    self.frames.push(frame);
                }
                other => return Err(PlaybackError(format!("unknown command {other}"))),
            }
        }
        Ok(())
    }

    pub fn num_frames(&self) -> usize {
        self.frames.len()
    }

    pub fn frame(&self, index: usize) -> &RecordedFrame {
        &self.frames[index]
    }

    /// Draws frame `index` on `renderer`, which must be the one the stream was parsed with.
    pub fn draw_frame(&self, renderer: &mut dyn DebugRenderer, index: usize) {
        let frame = &self.frames[index];
        for l in &frame.lines {
            renderer.draw_line(l.from, l.to, l.color);
        }
        for t in &frame.triangles {
            renderer.draw_triangle(t.v[0], t.v[1], t.v[2], t.color, t.cast_shadow);
        }
        for t in &frame.texts {
            renderer.draw_text_3d(t.position, &t.text, t.color, t.height);
        }
        for g in &frame.geometries {
            let geometry = &self.geometries[&g.geometry_id];
            renderer.draw_geometry_placed(
                &g.model,
                g.color,
                geometry,
                g.cull,
                g.cast_shadow,
                g.mode,
            );
        }
    }
}

fn read_frame(inp: &mut dyn StreamIn) -> RecordedFrame {
    let mut frame = RecordedFrame::default();
    // Element counts come from the stream; stop at the first failed read instead of trusting them.
    let count = |inp: &mut dyn StreamIn| -> u32 { inp.read_value() };
    for _ in 0..count(inp) {
        let from = inp.read_value();
        let to = inp.read_value();
        let mut color = Color::default();
        color.read_from(inp);
        if inp.is_failed() {
            return frame;
        }
        frame.lines.push(LineBlob { from, to, color });
    }
    for _ in 0..count(inp) {
        let v = inp.read_value();
        let mut color = Color::default();
        color.read_from(inp);
        let cast_shadow = cast_shadow_from(inp.read_value());
        if inp.is_failed() {
            return frame;
        }
        frame.triangles.push(TriangleBlob {
            v,
            color,
            cast_shadow,
        });
    }
    for _ in 0..count(inp) {
        let position = inp.read_value();
        let text = inp.read_value();
        let mut color = Color::default();
        color.read_from(inp);
        let height = inp.read_value();
        if inp.is_failed() {
            return frame;
        }
        frame.texts.push(TextBlob {
            position,
            text,
            color,
            height,
        });
    }
    for _ in 0..count(inp) {
        let model = read_affine(inp);
        let mut color = Color::default();
        color.read_from(inp);
        let geometry_id = inp.read_value();
        let [cull, shadow, mode]: [u8; 3] = inp.read_value();
        if inp.is_failed() {
            return frame;
        }
        frame.geometries.push(GeometryBlob {
            model,
            color,
            geometry_id,
            cull: match cull {
                0 => CullMode::CullBackFace,
                1 => CullMode::CullFrontFace,
                _ => CullMode::Off,
            },
            cast_shadow: cast_shadow_from(shadow),
            mode: if mode == 0 {
                DrawMode::Solid
            } else {
                DrawMode::Wireframe
            },
        });
    }
    frame
}

fn cast_shadow_from(v: u8) -> CastShadow {
    if v == 0 {
        CastShadow::On
    } else {
        CastShadow::Off
    }
}

fn write_affine(out: &mut dyn StreamOut, m: &Affine3A) {
    out.write(&m.to_cols_array());
}

fn read_affine(inp: &mut dyn StreamIn) -> Affine3A {
    let cols: [f32; 12] = inp.read_value();
    Affine3A::from_cols_array(&cols)
}

impl StreamValue for Color {
    fn write_to(&self, out: &mut dyn StreamOut) {
        out.write_bytes(&self.to_array());
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        let mut b = self.to_array();
        inp.read_bytes(&mut b);
        *self = Color::from_array(b);
    }
}

impl StreamValue for DebugVertex {
    fn write_to(&self, out: &mut dyn StreamOut) {
        out.write(&self.position);
        out.write(&self.normal);
        out.write(&self.uv.to_array());
        self.color.write_to(out);
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.position);
        inp.read(&mut self.normal);
        let mut uv = self.uv.to_array();
        inp.read(&mut uv);
        self.uv = Vec2::from_array(uv);
        self.color.read_from(inp);
    }
}
