//! Binary save and restore of shapes.
//!
//! A shape is written as its sub type and user data followed by its own data
//! ([`ShapeSerializer::save`]); children and materials are written separately, so
//! [`save_shape_with_children`] can write each shared shape and material once. Every built-in
//! sub type has a serializer; user shapes register theirs with [`register_shape_serializer`].
//! Restored shapes hold exactly the saved data (compound trees, hull planes, mesh and height
//! field buffers are not rebuilt).

use std::any::Any;
use std::sync::{Arc, LazyLock, RwLock};

use super::compound::{CompoundData, SubShape};
use super::convex::ConvexCommon;
use super::convex_hull::{Face, MAX_POINTS_IN_HULL, Point};
use super::height_field::RangeBlock;
use super::static_compound::Node;
use super::*;
use crate::geometry::{AABox, Plane};
use crate::material::{MaterialRef, default_material};
use crate::math::Mat3A;
use crate::serialize::{
    IdToMaterialMap, IdToObjectMap, MaterialToIdMap, NULL_ID, ObjectToIdMap, RestoreError,
    at_least, check, fits, is_usable_inertia, is_valid_rotation, read_bytes, restore_material_list,
    save_material_list, write_bytes,
};
use crate::stream::{StreamIn, StreamOut};

pub type ShapeToIdMap = ObjectToIdMap<dyn Shape>;
pub type IdToShapeMap = IdToObjectMap<dyn Shape>;

/// Reads a shape's own data into a new shape.
pub type RestoreShapeFn = fn(&mut dyn StreamIn) -> Result<Box<dyn Shape>, RestoreError>;
/// Puts back the materials of a restored shape.
pub type SetMaterialsFn = fn(&mut dyn Shape, &[Option<MaterialRef>]) -> Result<(), RestoreError>;

/// How one shape sub type is written and read back.
#[derive(Clone, Copy, Debug)]
pub struct ShapeSerializer {
    /// Writes the shape's own data (after the sub type and user data written for it).
    pub save: fn(&dyn Shape, &mut dyn StreamOut),
    /// Reads that data into a new shape. Children are placeholders and materials are unset
    /// until `set_sub_shapes` and `set_materials` run.
    pub restore: RestoreShapeFn,
    /// The children, in the order `set_sub_shapes` takes them.
    pub sub_shapes: fn(&dyn Shape) -> Vec<ShapeRef>,
    pub set_sub_shapes: fn(&mut dyn Shape, &[ShapeRef]) -> Result<(), RestoreError>,
    /// The materials (`None` is the default material), in the order `set_materials` takes them.
    pub materials: fn(&dyn Shape) -> Vec<Option<MaterialRef>>,
    pub set_materials: SetMaterialsFn,
}

impl ShapeSerializer {
    /// A serializer for a shape without children or materials.
    pub fn leaf(save: fn(&dyn Shape, &mut dyn StreamOut), restore: RestoreShapeFn) -> Self {
        Self {
            save,
            restore,
            sub_shapes: |_| Vec::new(),
            set_sub_shapes: |_, s| expect_len(s.len(), 0),
            materials: |_| Vec::new(),
            set_materials: |_, m| expect_len(m.len(), 0),
        }
    }
}

static SERIALIZERS: LazyLock<RwLock<[Option<ShapeSerializer>; ShapeSubType::COUNT]>> =
    LazyLock::new(|| RwLock::new(builtin_serializers()));

/// Registers (or replaces) how shapes of `sub_type` are saved and restored.
pub fn register_shape_serializer(sub_type: ShapeSubType, serializer: ShapeSerializer) {
    SERIALIZERS.write().unwrap()[sub_type as usize] = Some(serializer);
}

fn serializer(sub_type: ShapeSubType) -> Option<ShapeSerializer> {
    SERIALIZERS.read().unwrap()[sub_type as usize]
}

impl dyn Shape {
    /// Writes the sub type, the user data and the shape's own data (not its children or
    /// materials). Shapes without a serializer write only the sub type and user data, which
    /// restore rejects.
    pub fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&(self.sub_type() as u8));
        out.write(&self.user_data());
        let s = serializer(self.sub_type());
        debug_assert!(s.is_some(), "no serializer for {:?}", self.sub_type());
        if let Some(s) = s {
            (s.save)(self, out);
        }
    }

    /// The children written by [`save_shape_with_children`].
    pub fn save_sub_shape_state(&self) -> Vec<ShapeRef> {
        serializer(self.sub_type()).map_or_else(Vec::new, |s| (s.sub_shapes)(self))
    }

    /// The materials written by [`save_shape_with_children`] (`None` is the default material).
    pub fn save_material_state(&self) -> Vec<Option<MaterialRef>> {
        serializer(self.sub_type()).map_or_else(Vec::new, |s| (s.materials)(self))
    }

    /// Puts back the children of a restored shape.
    pub fn restore_sub_shape_state(&mut self, sub_shapes: &[ShapeRef]) -> Result<(), RestoreError> {
        let s = serializer(self.sub_type()).ok_or_else(no_serializer)?;
        (s.set_sub_shapes)(self, sub_shapes)
    }

    /// Puts back the materials of a restored shape.
    pub fn restore_material_state(
        &mut self,
        materials: &[Option<MaterialRef>],
    ) -> Result<(), RestoreError> {
        let s = serializer(self.sub_type()).ok_or_else(no_serializer)?;
        (s.set_materials)(self, materials)
    }
}

fn no_serializer() -> RestoreError {
    RestoreError::new("No serializer for shape type")
}

fn restore_box(inp: &mut dyn StreamIn) -> Result<Box<dyn Shape>, RestoreError> {
    let index: u8 = inp.read_value();
    let user_data: u64 = inp.read_value();
    if inp.is_failed() {
        return Err(RestoreError::new("Failed to read type id"));
    }
    let sub_type = *ShapeSubType::ALL
        .get(index as usize)
        .ok_or_else(|| RestoreError::new("Invalid shape type"))?;
    let s = serializer(sub_type).ok_or_else(no_serializer)?;
    let mut shape = (s.restore)(inp)?;
    if inp.is_failed() {
        return Err(RestoreError::new("Failed to restore shape"));
    }
    debug_assert_eq!(shape.sub_type(), sub_type);
    shape.set_user_data(user_data);
    Ok(shape)
}

/// Rejects a restored shape (with its children) that a world cannot use: bounds or center of
/// mass that are not finite or do not fit the broadphase, a mass or inertia that is not finite,
/// or more sub shape id bits than an id holds.
pub(crate) fn check_restored(shape: &dyn Shape) -> Result<(), RestoreError> {
    let b = shape.local_bounds();
    let mut valid = fits(b.min)
        && fits(b.max)
        && b.min.cmple(b.max).all()
        && fits(shape.center_of_mass())
        && shape.inner_radius().is_finite()
        && shape.sub_shape_id_bits_recursive() <= SubShapeId::MAX_BITS;
    if valid && !shape.must_be_static() {
        let mp = shape.mass_properties();
        valid = at_least(mp.mass, 0.0) && is_usable_inertia(&mp.inertia);
    }
    check(valid, "shape data")
}

/// Reads a shape written by `save_binary_state`. Children are placeholders (empty shapes) and
/// materials are the default ones until `restore_sub_shape_state` / `restore_material_state`.
pub fn restore_shape_from_binary_state(inp: &mut dyn StreamIn) -> Result<ShapeRef, RestoreError> {
    let shape = restore_box(inp)?;
    check_restored(&*shape)?;
    Ok(ShapeRef::from(shape))
}

/// Writes `shape` with its children and materials. A shape or material already in the maps
/// is written as its id only.
pub fn save_shape_with_children(
    shape: &ShapeRef,
    out: &mut dyn StreamOut,
    shapes: &mut ShapeToIdMap,
    materials: &mut MaterialToIdMap,
) {
    if let Some(id) = shapes.get(shape) {
        out.write(&id);
        return;
    }
    out.write(&shapes.insert(shape));
    shape.save_binary_state(out);
    let sub_shapes = shape.save_sub_shape_state();
    out.write(&(sub_shapes.len() as u32));
    for s in &sub_shapes {
        save_shape_with_children(s, out, shapes, materials);
    }
    save_material_list(out, &shape.save_material_state(), materials);
}

/// Reads what [`save_shape_with_children`] wrote (or a [`NULL_ID`] as `None`), sharing the
/// shapes and materials restored before.
pub fn restore_shape_with_children(
    inp: &mut dyn StreamIn,
    shapes: &mut IdToShapeMap,
    materials: &mut IdToMaterialMap,
) -> Result<Option<ShapeRef>, RestoreError> {
    let id: u32 = inp.read_value();
    if inp.is_failed() {
        return Err(RestoreError::new("Failed to read shape id"));
    }
    if id == NULL_ID {
        return Ok(None);
    }
    if let Some(s) = shapes.get(id as usize) {
        return Ok(Some(s.clone()));
    }
    if id as usize != shapes.len() {
        return Err(RestoreError::new("Invalid shape id"));
    }
    let mut shape = restore_box(inp)?;
    // The id is taken before the children, which come after it.
    shapes.push(placeholder());
    let len: u32 = inp.read_value();
    if inp.is_failed() {
        return Err(RestoreError::new("Failed to read stream"));
    }
    let sub_shapes = (0..len)
        .map(|_| {
            restore_shape_with_children(inp, shapes, materials)?
                .ok_or_else(|| RestoreError::new("Missing sub shape"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    shape.restore_sub_shape_state(&sub_shapes)?;
    let list = restore_material_list(inp, materials)?;
    shape.restore_material_state(&list)?;
    check_restored(&*shape)?;
    let shape = ShapeRef::from(shape);
    shapes[id as usize] = shape.clone();
    Ok(Some(shape))
}

fn placeholder() -> ShapeRef {
    Arc::new(EmptyShape::default())
}

fn expect_len(len: usize, expected: usize) -> Result<(), RestoreError> {
    if len == expected {
        Ok(())
    } else {
        Err(RestoreError::new("Wrong number of sub shapes or materials"))
    }
}

fn get<T: Shape>(s: &dyn Shape) -> &T {
    s.downcast_ref()
        .expect("serializer used for another shape type")
}

fn get_mut<T: Shape>(s: &mut dyn Shape) -> &mut T {
    (s as &mut dyn Any)
        .downcast_mut()
        .expect("serializer used for another shape type")
}

fn write_list<T>(out: &mut dyn StreamOut, items: &[T], f: impl Fn(&mut dyn StreamOut, &T)) {
    out.write(&(items.len() as u32));
    items.iter().for_each(|i| f(out, i));
}

/// Reads a list written by `write_list`; stops at the first failed read.
fn read_list<T>(inp: &mut dyn StreamIn, f: impl Fn(&mut dyn StreamIn) -> T) -> Vec<T> {
    let len: u32 = inp.read_value();
    let mut v = Vec::with_capacity((len as usize).min(1024));
    for _ in 0..len {
        if inp.is_failed() {
            break;
        }
        v.push(f(inp));
    }
    v
}

fn write_bounds(out: &mut dyn StreamOut, b: &AABox) {
    out.write(&b.min);
    out.write(&b.max);
}

fn read_bounds(inp: &mut dyn StreamIn) -> AABox {
    let min = inp.read_value();
    AABox::new(min, inp.read_value())
}

fn write_plane(out: &mut dyn StreamOut, p: &Plane) {
    out.write(&p.normal());
    out.write(&p.constant());
}

fn read_plane(inp: &mut dyn StreamIn) -> Plane {
    let normal = inp.read_value();
    Plane::new(normal, inp.read_value())
}

fn read_common(inp: &mut dyn StreamIn) -> ConvexCommon {
    ConvexCommon {
        density: inp.read_value(),
        ..ConvexCommon::default()
    }
}

/// Materials of a single optional material field.
macro_rules! single_material {
    ($t:ty, $($field:ident).+) => {
        (
            (|s: &dyn Shape| vec![get::<$t>(s).$($field).+.clone()])
                as fn(&dyn Shape) -> Vec<Option<MaterialRef>>,
            (|s: &mut dyn Shape, m: &[Option<MaterialRef>]| {
                expect_len(m.len(), 1)?;
                get_mut::<$t>(s).$($field).+ = m[0].clone();
                Ok(())
            }) as SetMaterialsFn,
        )
    };
}

/// A convex shape: the density, then `save`; materials from its `common` field. `valid` checks
/// the restored shape.
macro_rules! convex {
    (
        $t:ty,
        |$s:ident, $out:ident| $save:block,
        |$inp:ident, $common:ident| $restore:expr,
        |$v:ident| $valid:expr
    ) => {{
        let (materials, set_materials) = single_material!($t, common.material);
        ShapeSerializer {
            save: |shape, $out| {
                let $s = get::<$t>(shape);
                $out.write(&$s.common.density);
                $save
            },
            restore: |$inp| {
                let $common = read_common($inp);
                let $v: $t = $restore;
                check($valid, "convex shape")?;
                Ok(Box::new($v) as Box<dyn Shape>)
            },
            materials,
            set_materials,
            ..ShapeSerializer::leaf(|_, _| {}, |_| Err(no_serializer()))
        }
    }};
}

/// Materials of a `Vec<MaterialRef>` field (`None` restores the default material).
macro_rules! material_list {
    ($t:ty) => {
        (
            (|s: &dyn Shape| {
                get::<$t>(s)
                    .materials
                    .iter()
                    .map(|m| Some(m.clone()))
                    .collect()
            }) as fn(&dyn Shape) -> Vec<Option<MaterialRef>>,
            (|s: &mut dyn Shape, m: &[Option<MaterialRef>]| {
                get_mut::<$t>(s).materials = m
                    .iter()
                    .map(|m| m.clone().unwrap_or_else(|| default_material().clone()))
                    .collect();
                Ok(())
            }) as SetMaterialsFn,
        )
    };
}

/// A decorator: `save`, with the inner shape as its only child. `valid` checks the shape once
/// its inner shape is set.
macro_rules! decorated {
    (
        $t:ty,
        |$s:ident, $out:ident| $save:block,
        |$inp:ident, $inner:ident| $restore:expr,
        |$v:ident| $valid:expr
    ) => {
        ShapeSerializer {
            save: |shape, $out| {
                let $s = get::<$t>(shape);
                $save
            },
            restore: |$inp| {
                let $inner = placeholder();
                Ok(Box::new($restore) as Box<dyn Shape>)
            },
            sub_shapes: |s| vec![get::<$t>(s).inner.clone()],
            set_sub_shapes: |s, sub| {
                expect_len(sub.len(), 1)?;
                let $v = get_mut::<$t>(s);
                $v.inner = sub[0].clone();
                check($valid, "decorated shape")
            },
            ..ShapeSerializer::leaf(|_, _| {}, |_| Err(no_serializer()))
        }
    };
}

fn write_compound(out: &mut dyn StreamOut, c: &CompoundData) {
    out.write(&c.center_of_mass);
    write_bounds(out, &c.local_bounds);
    out.write(&c.inner_radius);
    write_list(out, &c.sub_shapes, |out, s| {
        out.write(&s.user_data);
        out.write(&s.position_com);
        out.write(&s.rotation);
        out.write(&s.is_rotation_identity);
    });
}

fn read_compound(inp: &mut dyn StreamIn) -> CompoundData {
    CompoundData {
        center_of_mass: inp.read_value(),
        local_bounds: read_bounds(inp),
        inner_radius: inp.read_value(),
        sub_shapes: read_list(inp, |inp| SubShape {
            shape: placeholder(),
            user_data: inp.read_value(),
            position_com: inp.read_value(),
            rotation: inp.read_value(),
            is_rotation_identity: inp.read_value(),
        }),
        user_data: 0,
    }
}

fn set_compound_children(c: &mut CompoundData, sub: &[ShapeRef]) -> Result<(), RestoreError> {
    expect_len(sub.len(), c.sub_shapes.len())?;
    let valid = c
        .sub_shapes
        .iter()
        .all(|s| fits(s.position_com) && is_valid_rotation(s.rotation));
    check(valid, "compound child transform")?;
    for (s, shape) in c.sub_shapes.iter_mut().zip(sub) {
        s.shape = shape.clone();
    }
    Ok(())
}

/// A compound: `save` after the shared compound data, the children as sub shapes.
macro_rules! compound {
    ($t:ty, |$s:ident, $out:ident| $save:block, |$inp:ident, $compound:ident| $restore:expr) => {
        ShapeSerializer {
            save: |shape, $out| {
                let $s = get::<$t>(shape);
                write_compound($out, &$s.compound);
                $save
            },
            restore: |$inp| {
                let $compound = read_compound($inp);
                Ok(Box::new($restore) as Box<dyn Shape>)
            },
            sub_shapes: |s| {
                get::<$t>(s)
                    .compound
                    .sub_shapes
                    .iter()
                    .map(|c| c.shape.clone())
                    .collect()
            },
            set_sub_shapes: |s, sub| set_compound_children(&mut get_mut::<$t>(s).compound, sub),
            ..ShapeSerializer::leaf(|_, _| {}, |_| Err(no_serializer()))
        }
    };
}

/// True when every index of the hull is in range and its values are finite.
fn is_valid_hull(h: &ConvexHullShape) -> bool {
    let (num_points, num_faces) = (h.points.len(), h.faces.len());
    (1..=MAX_POINTS_IN_HULL).contains(&num_points)
        && num_faces > 0
        && h.planes.len() == num_faces
        && h.points.iter().all(|p| {
            p.position.is_finite()
                && (1..=3).contains(&p.num_faces)
                && p.faces[..p.num_faces].iter().all(|&f| f < num_faces)
        })
        && h.faces.iter().all(|f| {
            f.num_vertices >= 3
                && f.first_vertex as usize + f.num_vertices as usize <= h.vertex_idx.len()
        })
        && h.vertex_idx.iter().all(|&v| (v as usize) < num_points)
        && h.planes
            .iter()
            .all(|p| p.normal().is_normalized() && p.constant().is_finite())
        && at_least(h.convex_radius, 0.0)
        && at_least(h.volume, 0.0)
        && at_least(h.inner_radius, 0.0)
        && h.density.is_finite()
}

fn builtin_serializers() -> [Option<ShapeSerializer>; ShapeSubType::COUNT] {
    use ShapeSubType as T;
    let mut t = [None; ShapeSubType::COUNT];
    t[T::Sphere as usize] = Some(convex!(
        SphereShape,
        |s, out| { out.write(&s.radius) },
        |inp, common| SphereShape {
            radius: inp.read_value(),
            common,
        },
        |s| at_least(s.radius, f32::MIN_POSITIVE)
    ));
    t[T::Box as usize] = Some(convex!(
        BoxShape,
        |s, out| {
            out.write(&s.half_extent);
            out.write(&s.convex_radius);
        },
        |inp, common| BoxShape {
            half_extent: inp.read_value(),
            convex_radius: inp.read_value(),
            common,
        },
        |s| at_least(s.convex_radius, 0.0)
            && at_least(s.half_extent.min_element(), s.convex_radius)
    ));
    t[T::Capsule as usize] = Some(convex!(
        CapsuleShape,
        |s, out| {
            out.write(&s.radius);
            out.write(&s.half_height_of_cylinder);
        },
        |inp, common| CapsuleShape {
            radius: inp.read_value(),
            half_height_of_cylinder: inp.read_value(),
            common,
        },
        |s| at_least(s.radius, f32::MIN_POSITIVE) && at_least(s.half_height_of_cylinder, 0.0)
    ));
    t[T::TaperedCapsule as usize] = Some(convex!(
        TaperedCapsuleShape,
        |s, out| {
            out.write(&s.center_of_mass);
            out.write(&[
                s.top_radius,
                s.bottom_radius,
                s.top_center,
                s.bottom_center,
                s.convex_radius,
                s.sin_alpha,
                s.tan_alpha,
            ]);
        },
        |inp, common| {
            let center_of_mass = inp.read_value();
            let [
                top_radius,
                bottom_radius,
                top_center,
                bottom_center,
                convex_radius,
                sin_alpha,
                tan_alpha,
            ] = inp.read_value::<[f32; 7]>();
            TaperedCapsuleShape {
                center_of_mass,
                top_radius,
                bottom_radius,
                top_center,
                bottom_center,
                convex_radius,
                sin_alpha,
                tan_alpha,
                common,
            }
        },
        |s| s.center_of_mass.is_finite()
            && at_least(s.top_radius, f32::MIN_POSITIVE)
            && at_least(s.bottom_radius, f32::MIN_POSITIVE)
            && at_least(s.top_center, s.bottom_center)
            && at_least(s.convex_radius, 0.0)
            && s.convex_radius <= s.top_radius.min(s.bottom_radius)
            && (-1.0..=1.0).contains(&s.sin_alpha)
            && s.tan_alpha.is_finite()
    ));
    t[T::Cylinder as usize] = Some(convex!(
        CylinderShape,
        |s, out| {
            out.write(&[s.half_height, s.radius, s.convex_radius]);
        },
        |inp, common| {
            let [half_height, radius, convex_radius] = inp.read_value::<[f32; 3]>();
            CylinderShape {
                half_height,
                radius,
                convex_radius,
                common,
            }
        },
        |s| at_least(s.convex_radius, 0.0)
            && at_least(s.half_height, s.convex_radius)
            && at_least(s.radius, s.convex_radius)
    ));
    t[T::TaperedCylinder as usize] = Some(convex!(
        TaperedCylinderShape,
        |s, out| {
            out.write(&[
                s.top,
                s.bottom,
                s.top_radius,
                s.bottom_radius,
                s.convex_radius,
            ]);
        },
        |inp, common| {
            let [top, bottom, top_radius, bottom_radius, convex_radius] =
                inp.read_value::<[f32; 5]>();
            TaperedCylinderShape {
                top,
                bottom,
                top_radius,
                bottom_radius,
                convex_radius,
                common,
            }
        },
        |s| at_least(s.convex_radius, 0.0)
            && at_least(s.top, s.bottom + 2.0 * s.convex_radius)
            && at_least(s.top_radius, s.convex_radius)
            && at_least(s.bottom_radius, s.convex_radius)
    ));
    t[T::Triangle as usize] = Some(convex!(
        TriangleShape,
        |s, out| {
            out.write(&[s.v1, s.v2, s.v3]);
            out.write(&s.convex_radius);
        },
        |inp, common| {
            let [v1, v2, v3] = inp.read_value::<[Vec3A; 3]>();
            TriangleShape {
                v1,
                v2,
                v3,
                convex_radius: inp.read_value(),
                common,
            }
        },
        |s| at_least(s.convex_radius, 0.0)
    ));
    let (materials, set_materials) = single_material!(ConvexHullShape, material);
    t[T::ConvexHull as usize] = Some(ShapeSerializer {
        save: |shape, out| {
            let s = get::<ConvexHullShape>(shape);
            out.write(&s.density);
            out.write(&s.center_of_mass);
            out.write(&s.inertia);
            write_bounds(out, &s.local_bounds);
            write_list(out, &s.points, |out, p| {
                out.write(&p.position);
                out.write(&(p.num_faces as u32));
                out.write(&p.faces.map(|f| f as u32));
            });
            write_list(out, &s.faces, |out, f| {
                out.write(&f.first_vertex);
                out.write(&f.num_vertices);
            });
            write_list(out, &s.planes, write_plane);
            write_bytes(out, &s.vertex_idx);
            out.write(&[s.convex_radius, s.volume, s.inner_radius]);
        },
        restore: |inp| {
            let density = inp.read_value();
            let center_of_mass = inp.read_value();
            let inertia: Mat3A = inp.read_value();
            let local_bounds = read_bounds(inp);
            let points = read_list(inp, |inp| Point {
                position: inp.read_value(),
                num_faces: inp.read_value::<u32>() as usize,
                faces: inp.read_value::<[u32; 3]>().map(|f| f as usize),
            });
            let faces = read_list(inp, |inp| Face {
                first_vertex: inp.read_value(),
                num_vertices: inp.read_value(),
            });
            let planes = read_list(inp, read_plane);
            let vertex_idx = read_bytes(inp);
            let [convex_radius, volume, inner_radius] = inp.read_value::<[f32; 3]>();
            let hull = ConvexHullShape {
                center_of_mass,
                inertia,
                local_bounds,
                points,
                faces,
                planes,
                vertex_idx,
                convex_radius,
                volume,
                inner_radius,
                user_data: 0,
                material: None,
                density,
            };
            check(inp.is_failed() || is_valid_hull(&hull), "convex hull")?;
            Ok(Box::new(hull) as Box<dyn Shape>)
        },
        materials,
        set_materials,
        ..ShapeSerializer::leaf(|_, _| {}, |_| Err(no_serializer()))
    });
    t[T::Empty as usize] = Some(ShapeSerializer::leaf(
        |s, out| out.write(&get::<EmptyShape>(s).center_of_mass),
        |inp| Ok(Box::new(EmptyShape::new(inp.read_value())) as Box<dyn Shape>),
    ));
    let (materials, set_materials) = single_material!(PlaneShape, material);
    t[T::Plane as usize] = Some(ShapeSerializer {
        save: |shape, out| {
            let s = get::<PlaneShape>(shape);
            write_plane(out, &s.plane);
            out.write(&s.half_extent);
        },
        restore: |inp| {
            let plane = read_plane(inp);
            let half_extent = inp.read_value();
            let valid = plane.normal().is_normalized()
                && plane.constant().is_finite()
                && at_least(half_extent, 0.0);
            check(inp.is_failed() || valid, "plane")?;
            Ok(Box::new(PlaneShape::new(plane, half_extent)) as Box<dyn Shape>)
        },
        materials,
        set_materials,
        ..ShapeSerializer::leaf(|_, _| {}, |_| Err(no_serializer()))
    });
    t[T::Scaled as usize] = Some(decorated!(
        ScaledShape,
        |s, out| { out.write(&s.scale) },
        |inp, inner| ScaledShape::new(inner, inp.read_value()),
        |s| s.scale.is_finite()
            && !scale_helpers::is_zero_scale(s.scale)
            && s.inner.is_valid_scale(s.scale)
    ));
    t[T::RotatedTranslated as usize] = Some(decorated!(
        RotatedTranslatedShape,
        |s, out| {
            out.write(&s.center_of_mass);
            out.write(&s.rotation);
            out.write(&s.is_rotation_identity);
        },
        |inp, inner| RotatedTranslatedShape {
            inner,
            center_of_mass: inp.read_value(),
            rotation: inp.read_value(),
            is_rotation_identity: inp.read_value(),
            user_data: 0,
        },
        |s| fits(s.center_of_mass) && is_valid_rotation(s.rotation)
    ));
    t[T::OffsetCenterOfMass as usize] = Some(decorated!(
        OffsetCenterOfMassShape,
        |s, out| { out.write(&s.offset) },
        |inp, inner| OffsetCenterOfMassShape::new(inner, inp.read_value()),
        |s| fits(s.offset)
    ));
    t[T::StaticCompound as usize] = Some(compound!(
        StaticCompoundShape,
        |s, out| {
            write_list(out, &s.nodes, |out, n| {
                out.write(&n.bounds);
                out.write(&n.properties);
            });
        },
        |inp, compound| {
            let shape = StaticCompoundShape {
                compound,
                nodes: read_list(inp, |inp| Node {
                    bounds: inp.read_value(),
                    properties: inp.read_value(),
                }),
            };
            check(inp.is_failed() || shape.is_valid_tree(), "compound tree")?;
            shape
        }
    ));
    t[T::MutableCompound as usize] = Some(compound!(
        MutableCompoundShape,
        |s, out| {
            write_list(out, &s.sub_shape_bounds, write_bounds);
        },
        |inp, compound| {
            let shape = MutableCompoundShape {
                compound,
                sub_shape_bounds: read_list(inp, read_bounds),
            };
            let valid = shape.sub_shape_bounds.len() == shape.compound.sub_shapes.len();
            check(inp.is_failed() || valid, "compound bounds")?;
            shape
        }
    ));
    let (materials, _) = material_list!(MeshShape);
    t[T::Mesh as usize] = Some(ShapeSerializer {
        save: |shape, out| write_bytes(out, &get::<MeshShape>(shape).tree),
        restore: |inp| {
            let tree = read_bytes(inp);
            check(
                inp.is_failed() || MeshShape::is_valid_tree(&tree),
                "mesh tree",
            )?;
            Ok(Box::new(MeshShape {
                tree,
                materials: Vec::new(),
                user_data: 0,
            }) as Box<dyn Shape>)
        },
        materials,
        set_materials: |s, m| {
            let mesh = get::<MeshShape>(s);
            let valid = m.len() <= MAX_MESH_MATERIALS
                && (m.is_empty() || mesh.max_material_index() < m.len());
            check(valid, "mesh materials")?;
            (material_list!(MeshShape).1)(s, m)
        },
        ..ShapeSerializer::leaf(|_, _| {}, |_| Err(no_serializer()))
    });
    let (materials, _) = material_list!(HeightFieldShape);
    let set_height_field_materials: SetMaterialsFn = |s, m| {
        let valid = m.len() <= MAX_HEIGHT_FIELD_MATERIALS
            && (m.len() < 2 || get::<HeightFieldShape>(s).max_material_index() < m.len());
        check(valid, "height field materials")?;
        (material_list!(HeightFieldShape).1)(s, m)
    };
    t[T::HeightField as usize] = Some(ShapeSerializer {
        save: |shape, out| {
            let s = get::<HeightFieldShape>(shape);
            out.write(&s.offset);
            out.write(&s.scale);
            out.write(&[s.sample_count, s.block_size, s.bits_per_sample]);
            out.write(&[s.min_sample, s.max_sample]);
            write_list(out, &s.range_blocks, |out, b| {
                out.write(&b.min);
                out.write(&b.max);
            });
            write_bytes(out, &s.height_samples);
            write_bytes(out, &s.active_edges);
            write_bytes(out, &s.material_indices);
            out.write(&s.num_bits_per_material_index);
        },
        restore: |inp| {
            let offset = inp.read_value();
            let scale = inp.read_value();
            let [sample_count, block_size, bits_per_sample] = inp.read_value::<[u32; 3]>();
            let [min_sample, max_sample] = inp.read_value::<[u16; 2]>();
            let range_blocks = read_list(inp, |inp| RangeBlock {
                min: inp.read_value(),
                max: inp.read_value(),
            });
            let height_samples = read_bytes(inp);
            let active_edges = read_bytes(inp);
            let material_indices = read_bytes(inp);
            let num_bits_per_material_index = inp.read_value();
            if !(1..=MAX_BITS_PER_SAMPLE).contains(&bits_per_sample) && !inp.is_failed() {
                return Err(RestoreError::new("Invalid height field bits per sample"));
            }
            let shape = HeightFieldShape {
                offset,
                scale,
                sample_count,
                block_size,
                bits_per_sample,
                sample_mask: ((1u32 << bits_per_sample.min(16)) - 1) as u16,
                min_sample,
                max_sample,
                range_blocks,
                height_samples,
                active_edges,
                materials: Vec::new(),
                material_indices,
                num_bits_per_material_index,
                user_data: 0,
            };
            check(inp.is_failed() || shape.is_valid_layout(), "height field")?;
            Ok(Box::new(shape) as Box<dyn Shape>)
        },
        materials,
        set_materials: set_height_field_materials,
        ..ShapeSerializer::leaf(|_, _| {}, |_| Err(no_serializer()))
    });
    t
}

#[cfg(test)]
pub(crate) mod tests;
