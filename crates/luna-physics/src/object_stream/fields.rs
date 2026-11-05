//! How attribute values map to Rust types: primitives, arrays, embedded objects, references
//! and the encodings for fields whose type differs from Jolt's.

use std::marker::PhantomData;
use std::sync::Arc;

use glam::{DVec3, Mat3A, Mat4, Quat, UVec4, Vec3, Vec3A, Vec4};

use super::{
    Codec, DataType, Fields, Kind, ObjectStreamError, OsClass, OsField, OsRef, ReadContext, Result,
    TypeDecl, Value, WriteContext,
};

fn mismatch<T>() -> Result<T> {
    Err(ObjectStreamError::new("Attribute has an unexpected type"))
}

macro_rules! primitive {
    ($ty:ty, $dt:ident, |$w:ident| $write:expr, $pat:pat => $read:expr) => {
        impl OsField for $ty {
            fn decl() -> TypeDecl {
                TypeDecl::primitive(DataType::$dt)
            }
            fn write(&self, _w: &mut WriteContext) -> Value {
                let $w = self;
                $write
            }
            fn read(v: &Value, _r: &mut ReadContext) -> Result<Self> {
                match v {
                    $pat => Ok($read),
                    _ => mismatch(),
                }
            }
        }
    };
}

primitive!(u8, U8, |v| Value::U8(*v), Value::U8(v) => *v);
primitive!(u16, U16, |v| Value::U16(*v), Value::U16(v) => *v);
primitive!(i32, Int, |v| Value::Int(*v), Value::Int(v) => *v);
primitive!(u32, U32, |v| Value::U32(*v), Value::U32(v) => *v);
primitive!(u64, U64, |v| Value::U64(*v), Value::U64(v) => *v);
primitive!(f32, Float, |v| Value::Float(*v), Value::Float(v) => *v);
primitive!(f64, Double, |v| Value::Double(*v), Value::Double(v) => *v);
primitive!(bool, Bool, |v| Value::Bool(*v), Value::Bool(v) => *v);
primitive!(String, String, |v| Value::String(v.clone()), Value::String(v) => v.clone());
primitive!(Vec3, Float3, |v| Value::Float3(v.to_array()), Value::Float3(v) => Vec3::from_array(*v));
primitive!(Vec3A, Vec3, |v| Value::Vec3(v.to_array()), Value::Vec3(v) => Vec3A::from_array(*v));
primitive!(DVec3, DVec3, |v| Value::DVec3(v.to_array()), Value::DVec3(v) => DVec3::from_array(*v));
primitive!(Vec4, Vec4, |v| Value::Vec4(v.to_array()), Value::Vec4(v) => Vec4::from_array(*v));
primitive!(UVec4, UVec4, |v| Value::UVec4(v.to_array()), Value::UVec4(v) => UVec4::from_array(*v));
primitive!(Quat, Quat, |v| Value::Quat(v.to_array()), Value::Quat(v) => Quat::from_array(*v));
primitive!(Mat4, Mat44, |v| Value::Mat44(v.to_cols_array()), Value::Mat44(v) => Mat4::from_cols_array(v));
// Indices (Jolt's `uint`).
primitive!(usize, U32, |v| Value::U32(*v as u32), Value::U32(v) => *v as usize);
// Optional indices (Jolt's `int`, -1 for none).
primitive!(Option<usize>, Int, |v| Value::Int(v.map_or(-1, |i| i as i32)),
    Value::Int(v) => usize::try_from(*v).ok());

impl<T: OsField> OsField for Vec<T> {
    fn decl() -> TypeDecl {
        T::decl().array_of()
    }
    fn write(&self, w: &mut WriteContext) -> Value {
        Value::Array(self.iter().map(|e| e.write(w)).collect())
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Self> {
        match v {
            Value::Array(a) => a.iter().map(|e| T::read(e, r)).collect(),
            _ => mismatch(),
        }
    }
}

/// A fixed size array: reading fails unless the stream has exactly `N` elements.
impl<T: OsField, const N: usize> OsField for [T; N] {
    fn decl() -> TypeDecl {
        T::decl().array_of()
    }
    fn write(&self, w: &mut WriteContext) -> Value {
        Value::Array(self.iter().map(|e| e.write(w)).collect())
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Self> {
        let Value::Array(a) = v else {
            return mismatch();
        };
        if a.len() != N {
            return Err(ObjectStreamError::new(
                "Array has the wrong number of elements",
            ));
        }
        let elements: Vec<T> = a.iter().map(|e| T::read(e, r)).collect::<Result<_>>()?;
        Ok(elements.try_into().ok().expect("length checked"))
    }
}

/// An embedded object.
impl<T: OsClass> OsField for T {
    fn decl() -> TypeDecl {
        TypeDecl {
            depth: 0,
            kind: Kind::Instance(T::NAME),
        }
    }
    fn write(&self, w: &mut WriteContext) -> Value {
        Value::Instance(self.to_fields(w))
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Self> {
        match v {
            Value::Instance(fields) => T::read_fields(fields, r),
            _ => mismatch(),
        }
    }
}

/// A reference that may be null. An identifier that names no object of a fitting class reads
/// as `None`.
impl<T: OsRef> OsField for Option<T> {
    fn decl() -> TypeDecl {
        TypeDecl {
            depth: 0,
            kind: Kind::Ref(T::CLASS),
        }
    }
    fn write(&self, w: &mut WriteContext) -> Value {
        match self {
            Some(o) => w.reference(o),
            None => Value::Ref(0),
        }
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Self> {
        match v {
            Value::Ref(id) => r.resolve(*id),
            _ => mismatch(),
        }
    }
}

/// Implements [`OsField`] for a reference that may not be null: a missing object fails the
/// read.
macro_rules! required_ref {
    ($ty:ty) => {
        impl $crate::object_stream::OsField for $ty {
            fn decl() -> $crate::object_stream::TypeDecl {
                <Option<$ty> as $crate::object_stream::OsField>::decl()
            }
            fn write(
                &self,
                w: &mut $crate::object_stream::WriteContext,
            ) -> $crate::object_stream::Value {
                w.reference(self)
            }
            fn read(
                v: &$crate::object_stream::Value,
                r: &mut $crate::object_stream::ReadContext,
            ) -> $crate::object_stream::Result<Self> {
                <Option<$ty> as $crate::object_stream::OsField>::read(v, r)?.ok_or_else(|| {
                    $crate::object_stream::ObjectStreamError::new(concat!(
                        "Missing object for a reference to ",
                        stringify!($ty)
                    ))
                })
            }
        }
    };
}
pub(crate) use required_ref;

/// Jolt's `Color` (an embedded object with `uint8` r, g, b, a) for an RGBA array.
pub struct Color;

impl Codec<[u8; 4]> for Color {
    fn decl() -> TypeDecl {
        TypeDecl {
            depth: 0,
            kind: Kind::Instance("Color"),
        }
    }
    fn write(c: &[u8; 4], _w: &mut WriteContext) -> Value {
        let mut f = Fields::default();
        for (name, v) in ["r", "g", "b", "a"].into_iter().zip(c) {
            f.push(name, Value::U8(*v));
        }
        Value::Instance(f)
    }
    fn read(v: &Value, _r: &mut ReadContext) -> Result<[u8; 4]> {
        let Value::Instance(f) = v else {
            return mismatch();
        };
        // Jolt's default color is black, opaque.
        let mut c = [0, 0, 0, 255];
        for (name, out) in ["r", "g", "b", "a"].into_iter().zip(&mut c) {
            if let Some(Value::U8(x)) = f.get(name) {
                *out = *x;
            }
        }
        Ok(c)
    }
}

/// Jolt's `Float4` (four floats, no alignment) for a [`Vec4`].
pub struct Float4;

impl Codec<Vec4> for Float4 {
    fn decl() -> TypeDecl {
        TypeDecl::primitive(DataType::Float4)
    }
    fn write(v: &Vec4, _w: &mut WriteContext) -> Value {
        Value::Float4(v.to_array())
    }
    fn read(v: &Value, _r: &mut ReadContext) -> Result<Vec4> {
        match v {
            Value::Float4(v) => Ok(Vec4::from_array(*v)),
            _ => mismatch(),
        }
    }
}

/// Jolt's `Double3` (three doubles, no alignment) for a [`DVec3`].
pub struct Double3;

impl Codec<DVec3> for Double3 {
    fn decl() -> TypeDecl {
        TypeDecl::primitive(DataType::Double3)
    }
    fn write(v: &DVec3, _w: &mut WriteContext) -> Value {
        Value::Double3(v.to_array())
    }
    fn read(v: &Value, _r: &mut ReadContext) -> Result<DVec3> {
        match v {
            Value::Double3(v) => Ok(DVec3::from_array(*v)),
            _ => mismatch(),
        }
    }
}

/// A plain pointer (declared `pointer`, unlike a reference) to an object of class `T`.
pub struct Pointer<T>(PhantomData<T>);

impl<T: OsClass> Codec<Option<Arc<T>>> for Pointer<T> {
    fn decl() -> TypeDecl {
        TypeDecl {
            depth: 0,
            kind: Kind::Pointer(T::NAME),
        }
    }
    fn write(v: &Option<Arc<T>>, w: &mut WriteContext) -> Value {
        v.write(w)
    }
    fn read(v: &Value, r: &mut ReadContext) -> Result<Option<Arc<T>>> {
        Option::<Arc<T>>::read(v, r)
    }
}

/// A 3x3 matrix as Jolt's 4x4 one. A non-zero matrix gets 1 in the corner, like Jolt's inertia
/// tensors.
pub(crate) struct Mat44From3;

impl Codec<Mat3A> for Mat44From3 {
    fn decl() -> TypeDecl {
        TypeDecl::primitive(DataType::Mat44)
    }
    fn write(m: &Mat3A, _w: &mut WriteContext) -> Value {
        let corner = if *m == Mat3A::ZERO { 0.0 } else { 1.0 };
        let mut cols = Mat4::from_mat3a(*m).to_cols_array();
        cols[15] = corner;
        Value::Mat44(cols)
    }
    fn read(v: &Value, _r: &mut ReadContext) -> Result<Mat3A> {
        match v {
            Value::Mat44(c) => Ok(Mat3A::from_mat4(Mat4::from_cols_array(c))),
            _ => mismatch(),
        }
    }
}
