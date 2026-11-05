//! Jolt's reflection based object files: ObjectStreams in text (`.tof`) and binary (`.bof`).
//!
//! A stream declares each class it uses (attribute names and types) before the first object of
//! that class, then writes objects with an identifier each. References between objects are
//! identifiers, resolved once the whole stream is read, so shared objects stay shared. The first
//! object is the main one; the objects it references follow in the order they were first
//! referenced.
//!
//! Every type Jolt can stream has an attribute table here (the [`OsClass`] trait, written with
//! the `os_class!` macro), named and laid out like Jolt's, base class attributes first. Reading
//! matches attributes by name and type: unknown ones are skipped and missing ones keep their
//! defaults, so files of other versions load. `vec3` and `dvec3` attributes convert into each
//! other, so files written with single or double precision positions load in both builds;
//! writing uses the precision of this build. Polymorphic references (shape settings, materials,
//! group filters, constraint settings, paths, wheels, vehicle controllers) pick the type from
//! the class name of the referenced object.
//!
//! A body writes the shape settings it was made from (`BodyCreationSettings::shape_settings`,
//! which reading fills). Without them its built shape is turned back into settings; mesh, height
//! field and user shapes cannot be turned back and are written as no shape, as the reference
//! engine writes a body that holds only a built shape.
//!
//! Other crates add their own classes with [`register_class`] (and the `os_class!` macro), and
//! classes that a polymorphic reference can hold with [`register_shape_settings`],
//! [`register_material`], [`register_path`], [`register_constraint`],
//! [`register_vehicle_controller`] and [`register_group_filter`].

mod binary;
mod bodies;
mod constraints;
mod read;
mod shapes;
mod skeleton;
mod text;
mod vehicle;
mod write;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::HashMap;
use std::fmt;
use std::sync::{LazyLock, RwLock};

pub use read::ReadContext;
pub use write::WriteContext;

/// Text (`.tof`) or binary (`.bof`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamType {
    Text,
    Binary,
}

/// Why a stream could not be read or written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectStreamError(pub String);

impl ObjectStreamError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ObjectStreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ObjectStreamError {}

pub type Result<T> = std::result::Result<T, ObjectStreamError>;

/// Reads the main object of a stream (either format, recognized by its header).
pub fn read_object<T: OsObject>(data: &[u8]) -> Result<T> {
    read::read_object(data)
}

/// Writes `object` as the main object of a stream, followed by everything it references.
pub fn write_object<T: OsObject>(object: &T, stream_type: StreamType) -> Result<Vec<u8>> {
    write::write_object(object, stream_type)
}

/// The data types of a stream; the discriminants are the binary format's codes.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum DataType {
    Declare,
    Object,
    Instance,
    Pointer,
    Array,
    U8,
    U16,
    Int,
    U32,
    U64,
    Float,
    Bool,
    String,
    Float3,
    Vec3,
    Vec4,
    Quat,
    Mat44,
    Double,
    DVec3,
    DMat44,
    Double3,
    Float4,
    UVec4,
}

impl DataType {
    const ALL: [DataType; 24] = [
        DataType::Declare,
        DataType::Object,
        DataType::Instance,
        DataType::Pointer,
        DataType::Array,
        DataType::U8,
        DataType::U16,
        DataType::Int,
        DataType::U32,
        DataType::U64,
        DataType::Float,
        DataType::Bool,
        DataType::String,
        DataType::Float3,
        DataType::Vec3,
        DataType::Vec4,
        DataType::Quat,
        DataType::Mat44,
        DataType::Double,
        DataType::DVec3,
        DataType::DMat44,
        DataType::Double3,
        DataType::Float4,
        DataType::UVec4,
    ];

    fn from_code(code: u32) -> Option<Self> {
        Self::ALL.get(code as usize).copied()
    }

    /// The keyword of the text format.
    fn text(self) -> &'static str {
        match self {
            DataType::Declare => "declare",
            DataType::Object => "object",
            DataType::Instance => "instance",
            DataType::Pointer => "pointer",
            DataType::Array => "array",
            DataType::U8 => "uint8",
            DataType::U16 => "uint16",
            DataType::Int => "int",
            DataType::U32 => "uint32",
            DataType::U64 => "uint64",
            DataType::Float => "float",
            DataType::Bool => "bool",
            DataType::String => "string",
            DataType::Float3 => "float3",
            DataType::Vec3 => "vec3",
            DataType::Vec4 => "vec4",
            DataType::Quat => "quat",
            DataType::Mat44 => "mat44",
            DataType::Double => "double",
            DataType::DVec3 => "dvec3",
            DataType::DMat44 => "dmat44",
            DataType::Double3 => "double3",
            DataType::Float4 => "float4",
            DataType::UVec4 => "uvec4",
        }
    }

    fn from_text(word: &str) -> Option<Self> {
        let word = word.to_ascii_lowercase();
        Self::ALL.into_iter().find(|t| t.text() == word)
    }
}

/// An attribute value: a primitive, an array, the attributes of an embedded object, or the
/// identifier of a referenced object (0 for none).
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    U8(u8),
    U16(u16),
    Int(i32),
    U32(u32),
    U64(u64),
    Float(f32),
    Double(f64),
    Bool(bool),
    String(String),
    Float3([f32; 3]),
    Float4([f32; 4]),
    Double3([f64; 3]),
    Vec3([f32; 3]),
    DVec3([f64; 3]),
    Vec4([f32; 4]),
    UVec4([u32; 4]),
    Quat([f32; 4]),
    Mat44([f32; 16]),
    /// Three rotation columns and the translation.
    DMat44([f32; 12], [f64; 3]),
    Array(Vec<Value>),
    Instance(Fields),
    Ref(u32),
}

/// Attribute values by name, in declaration order when written.
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fields(pub Vec<(String, Value)>);

impl Fields {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    pub fn push(&mut self, name: &str, value: Value) {
        self.0.push((name.into(), value));
    }
}

/// A streamed object: its class name and attributes.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub class: String,
    pub fields: Fields,
}

/// The declared type of an attribute: array depth and element type.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeDecl {
    pub depth: u32,
    pub kind: Kind,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Primitive(DataType),
    /// An object embedded in its owner.
    Instance(&'static str),
    /// A reference to an object of (a class derived from) this class. Streams declare it as an
    /// instance, but its data is an identifier.
    Ref(&'static str),
    /// A plain pointer: declared as a pointer, its data is an identifier.
    Pointer(&'static str),
}

impl TypeDecl {
    pub const fn primitive(t: DataType) -> Self {
        Self {
            depth: 0,
            kind: Kind::Primitive(t),
        }
    }

    pub const fn array_of(self) -> Self {
        Self {
            depth: self.depth + 1,
            kind: self.kind,
        }
    }

    /// The class the stream has to declare for this attribute.
    fn class(self) -> Option<&'static str> {
        match self.kind {
            Kind::Primitive(_) => None,
            Kind::Instance(c) | Kind::Ref(c) | Kind::Pointer(c) => Some(c),
        }
    }
}

/// The attributes of a class, base class attributes first.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct ClassDecl {
    pub name: &'static str,
    pub attributes: Vec<(&'static str, TypeDecl)>,
    /// Objects of this class are never created.
    pub is_abstract: bool,
}

/// A value stored in an attribute.
pub trait OsField: Sized {
    #[doc(hidden)]
    fn decl() -> TypeDecl;
    #[doc(hidden)]
    fn write(&self, w: &mut WriteContext) -> Value;
    #[doc(hidden)]
    fn read(v: &Value, r: &mut ReadContext) -> Result<Self>;
}

/// An alternative encoding of a field of type `F` (for fields whose type differs from Jolt's).
#[doc(hidden)]
pub trait Codec<F> {
    fn decl() -> TypeDecl;
    fn write(f: &F, w: &mut WriteContext) -> Value;
    fn read(v: &Value, r: &mut ReadContext) -> Result<F>;
    /// Reads into an existing value; an encoding of the whole object (`(self) as Codec`)
    /// overrides this to set only the fields it covers.
    fn read_into(f: &mut F, v: &Value, r: &mut ReadContext) -> Result<()> {
        *f = Self::read(v, r)?;
        Ok(())
    }
}

/// A type with an attribute table: Jolt's class name and attributes.
pub trait OsClass: Sized + 'static {
    /// Jolt's class name.
    const NAME: &'static str;
    #[doc(hidden)]
    fn attributes(out: &mut Vec<(&'static str, TypeDecl)>);
    #[doc(hidden)]
    fn write_attributes(&self, w: &mut WriteContext, out: &mut Fields);
    #[doc(hidden)]
    fn read_attributes(&mut self, fields: &Fields, r: &mut ReadContext) -> Result<()>;
    /// The value attributes are read into.
    #[doc(hidden)]
    fn new_for_read() -> Self;
    /// Checks and completes a value after its attributes were read.
    #[doc(hidden)]
    fn finish_read(&mut self) -> Result<()> {
        Ok(())
    }

    #[doc(hidden)]
    fn declaration() -> ClassDecl {
        let mut attributes = Vec::new();
        Self::attributes(&mut attributes);
        ClassDecl {
            name: Self::NAME,
            attributes,
            is_abstract: false,
        }
    }

    #[doc(hidden)]
    fn read_fields(fields: &Fields, r: &mut ReadContext) -> Result<Self> {
        let mut v = Self::new_for_read();
        v.read_attributes(fields, r)?;
        v.finish_read()?;
        Ok(v)
    }

    #[doc(hidden)]
    fn to_fields(&self, w: &mut WriteContext) -> Fields {
        let mut fields = Fields::default();
        self.write_attributes(w, &mut fields);
        fields
    }
}

/// Something that is streamed as an object of its own: a main object, or the target of a
/// reference.
pub trait OsObject: Sized {
    #[doc(hidden)]
    fn to_object(&self, w: &mut WriteContext) -> Object;
    /// `None` when the object's class is not one this type can hold.
    #[doc(hidden)]
    fn from_object(object: &Object, r: &mut ReadContext) -> Result<Option<Self>>;
}

impl<T: OsClass> OsObject for T {
    fn to_object(&self, w: &mut WriteContext) -> Object {
        Object {
            class: T::NAME.into(),
            fields: self.to_fields(w),
        }
    }

    fn from_object(object: &Object, r: &mut ReadContext) -> Result<Option<Self>> {
        if object.class != T::NAME {
            return Ok(None);
        }
        T::read_fields(&object.fields, r).map(Some)
    }
}

/// A type held by reference: `CLASS` is the declared class of the reference, `key` the
/// identity that makes two references share one object (`None`: never shared).
pub trait OsRef: OsObject + Clone + 'static {
    #[doc(hidden)]
    const CLASS: &'static str;
    #[doc(hidden)]
    fn key(&self) -> Option<usize>;
}

impl<T: OsClass> OsRef for std::sync::Arc<T> {
    const CLASS: &'static str = T::NAME;
    fn key(&self) -> Option<usize> {
        Some(std::sync::Arc::as_ptr(self) as usize)
    }
}

impl<T: OsClass> OsObject for std::sync::Arc<T> {
    fn to_object(&self, w: &mut WriteContext) -> Object {
        (**self).to_object(w)
    }
    fn from_object(object: &Object, r: &mut ReadContext) -> Result<Option<Self>> {
        Ok(T::from_object(object, r)?.map(std::sync::Arc::new))
    }
}

/// The classes of this crate, by name.
static BUILT_IN: LazyLock<HashMap<&'static str, ClassDecl>> = LazyLock::new(|| {
    let mut decls = Vec::new();
    shapes::class_decls(&mut decls);
    bodies::class_decls(&mut decls);
    constraints::class_decls(&mut decls);
    vehicle::class_decls(&mut decls);
    skeleton::class_decls(&mut decls);
    #[cfg(test)]
    tests::class_decls(&mut decls);
    decls.into_iter().map(|d| (d.name, d)).collect()
});

/// Classes registered from outside this crate, by name.
static REGISTERED: LazyLock<RwLock<HashMap<&'static str, &'static ClassDecl>>> =
    LazyLock::new(Default::default);

/// Makes streams know class `T`, so it can be read and written as a main object, an embedded
/// object or the target of a reference. The classes its attributes use must be known too.
/// Registering a class again, or a class this crate already knows, changes nothing.
pub fn register_class<T: OsClass>() {
    if BUILT_IN.contains_key(T::NAME) {
        return;
    }
    REGISTERED
        .write()
        .unwrap()
        .entry(T::NAME)
        .or_insert_with(|| Box::leak(Box::new(T::declaration())));
}

/// Every class a stream can contain, by name.
pub(crate) fn class_decl(name: &str) -> Option<&'static ClassDecl> {
    BUILT_IN
        .get(name)
        .or_else(|| REGISTERED.read().unwrap().get(name).copied())
}

/// The classes registered for a polymorphic reference (a trait object): writing picks the
/// registered class of the object's type, reading the one named in the stream.
pub(crate) struct Family<B: ?Sized + 'static>(LazyLock<RwLock<Vec<Member<B>>>>);

struct Member<B: ?Sized> {
    name: &'static str,
    write: fn(&B, &mut WriteContext) -> Option<Object>,
    read: fn(&Object, &mut ReadContext) -> Result<std::sync::Arc<B>>,
}

impl<B: ?Sized> Clone for Member<B> {
    fn clone(&self) -> Self {
        Self { ..*self }
    }
}

impl<B: ?Sized + 'static> Family<B> {
    const fn new() -> Self {
        Self(LazyLock::new(Default::default))
    }

    fn add(&self, member: Member<B>) {
        let mut members = self.0.write().unwrap();
        if members.iter().all(|m| m.name != member.name) {
            members.push(member);
        }
    }

    // Copied out, as writing and reading may recurse into the same family.
    fn members(&self) -> Vec<Member<B>> {
        self.0.read().unwrap().clone()
    }

    /// The object of the registered class that `object` is, if any.
    pub(crate) fn write(&self, object: &B, w: &mut WriteContext) -> Option<Object> {
        self.members().iter().find_map(|m| (m.write)(object, w))
    }

    /// Reads `object` if its class is registered; `None` otherwise.
    pub(crate) fn read(
        &self,
        object: &Object,
        r: &mut ReadContext,
    ) -> Result<Option<std::sync::Arc<B>>> {
        let member = self.members().into_iter().find(|m| m.name == object.class);
        member.map(|m| (m.read)(object, r)).transpose()
    }
}

/// Defines a family and the function that registers a class into it.
macro_rules! family {
    ($(#[$doc:meta])* $family:ident, $register:ident, $tr:path) => {
        pub(crate) static $family: Family<dyn $tr> = Family::new();

        $(#[$doc])*
        pub fn $register<T: $tr + OsClass>() {
            fn write<T: $tr + OsClass>(object: &dyn $tr, w: &mut WriteContext) -> Option<Object> {
                let any: &dyn std::any::Any = object;
                any.downcast_ref::<T>().map(|t| t.to_object(w))
            }
            fn read<T: $tr + OsClass>(
                object: &Object,
                r: &mut ReadContext,
            ) -> Result<std::sync::Arc<dyn $tr>> {
                Ok(std::sync::Arc::new(T::read_fields(&object.fields, r)?))
            }
            register_class::<T>();
            $family.add(Member {
                name: T::NAME,
                write: write::<T>,
                read: read::<T>,
            });
        }
    };
}

family!(
    /// Registers shape settings class `T` (whose attributes start with `ShapeSettings`'s
    /// `"mUserData"`), so references to shape settings can hold it.
    SHAPE_SETTINGS,
    register_shape_settings,
    crate::shape::ShapeSettings
);
family!(
    /// Registers material class `T`, so references to materials can hold it.
    MATERIALS,
    register_material,
    crate::material::PhysicsMaterial
);
family!(
    /// Registers path class `T`, so path constraint settings can hold it.
    PATHS,
    register_path,
    crate::constraints::PathConstraintPath
);
family!(
    /// Registers two body constraint settings class `T` (whose attributes start with
    /// `ConstraintSettings`'s), so constraint settings in scenes and ragdolls can hold it.
    USER_CONSTRAINTS,
    register_constraint,
    crate::constraints::UserConstraintSettings
);
family!(
    /// Registers group filter class `T`, so collision groups can hold it.
    GROUP_FILTERS,
    register_group_filter,
    crate::layers::GroupFilter
);
family!(
    /// Registers vehicle controller settings class `T`, so vehicle constraint settings can
    /// hold it.
    VEHICLE_CONTROLLERS,
    register_vehicle_controller,
    crate::vehicle::VehicleControllerSettings
);

/// The declaration of a class Jolt only uses as a base: never created, with these attributes.
pub(crate) fn abstract_decl(
    name: &'static str,
    attributes: Vec<(&'static str, TypeDecl)>,
) -> ClassDecl {
    ClassDecl {
        name,
        attributes,
        is_abstract: true,
    }
}

/// The attributes of `B` (a base class) when it is the field `f` of `S`.
#[doc(hidden)]
pub fn base_attributes<S, B: OsClass>(_f: fn(&S) -> &B, out: &mut Vec<(&'static str, TypeDecl)>) {
    B::attributes(out);
}

/// The declared type of the field `f` of `S`.
#[doc(hidden)]
pub fn field_decl<S, F: OsField>(_f: fn(&S) -> &F) -> TypeDecl {
    F::decl()
}

/// The declared type of the field `f` of `S` in encoding `C`.
#[doc(hidden)]
pub fn codec_decl<S, F, C: Codec<F>>(_f: fn(&S) -> &F) -> TypeDecl {
    C::decl()
}

/// Implements [`OsClass`] from an attribute table:
///
/// ```ignore
/// os_class!(Type = "JoltName" [base_field, ...] {
///     "mAttribute": field.path,
///     "mOther": other as Codec,
///     "mWhole": (self) as Codec,
/// } new = expr; finish = |s| expr;);
/// ```
///
/// Base fields (classes Jolt derives from) come first; `new` (default `Default::default()`) is
/// the value attributes are read into, `finish` checks and completes it. `(self)` gives a codec
/// the whole object, for an attribute that maps to more than one field.
#[macro_export]
#[doc(hidden)]
macro_rules! os_class {
    (@path $s:ident, (self)) => {
        (*$s)
    };
    (@path $s:ident, $($field:tt).+) => {
        $s.$($field).+
    };
    (@decl , $($field:tt).+) => {
        $crate::object_stream::field_decl(|s: &Self| &$crate::os_class!(@path s, $($field).+))
    };
    (@decl $codec:ty, $($field:tt).+) => {
        $crate::object_stream::codec_decl::<Self, _, $codec>(
            |s: &Self| &$crate::os_class!(@path s, $($field).+),
        )
    };
    (@write , $f:expr, $w:ident) => {
        $crate::object_stream::OsField::write(&$f, $w)
    };
    (@write $codec:ty, $f:expr, $w:ident) => {
        <$codec as $crate::object_stream::Codec<_>>::write(&$f, $w)
    };
    (@read , $f:expr, $v:ident, $r:ident) => {
        $f = $crate::object_stream::OsField::read($v, $r)?
    };
    (@read $codec:ty, $f:expr, $v:ident, $r:ident) => {
        <$codec as $crate::object_stream::Codec<_>>::read_into(&mut $f, $v, $r)?
    };
    (@new) => {
        Default::default()
    };
    (@new $new:expr) => {
        $new
    };
    (
        $ty:ty = $name:literal $([$($($base:tt).+),+])? {
            $($attr:literal : $($field:tt).+ $(as $codec:ty)?),* $(,)?
        }
        $(new = $new:expr;)?
        $(finish = |$fs:ident| $finish:expr;)?
    ) => {
        impl $crate::object_stream::OsClass for $ty {
            const NAME: &'static str = $name;

            fn attributes(out: &mut Vec<(&'static str, $crate::object_stream::TypeDecl)>) {
                $($($crate::object_stream::base_attributes(|s: &Self| &s.$($base).+, out);)+)?
                $(out.push(($attr, $crate::os_class!(@decl $($codec)?, $($field).+)));)*
            }

            #[allow(unused_variables)]
            fn write_attributes(
                &self,
                w: &mut $crate::object_stream::WriteContext,
                out: &mut $crate::object_stream::Fields,
            ) {
                $($($crate::object_stream::OsClass::write_attributes(&self.$($base).+, w, out);)+)?
                $(out.push(
                    $attr,
                    $crate::os_class!(@write $($codec)?, $crate::os_class!(@path self, $($field).+), w),
                );)*
            }

            #[allow(unused_variables)]
            fn read_attributes(
                &mut self,
                fields: &$crate::object_stream::Fields,
                r: &mut $crate::object_stream::ReadContext,
            ) -> $crate::object_stream::Result<()> {
                $($($crate::object_stream::OsClass::read_attributes(&mut self.$($base).+, fields, r)?;)+)?
                $(if let Some(v) = fields.get($attr) {
                    $crate::os_class!(@read $($codec)?, $crate::os_class!(@path self, $($field).+), v, r);
                })*
                Ok(())
            }

            fn new_for_read() -> Self {
                $crate::os_class!(@new $($new)?)
            }

            $(fn finish_read(&mut self) -> $crate::object_stream::Result<()> {
                let $fs = self;
                $finish
            })?
        }
    };
}
pub use crate::os_class;

/// Implements [`OsField`] for a field-less enum streamed as `uint32`.
#[macro_export]
#[doc(hidden)]
macro_rules! os_enum {
    ($ty:ty { $($variant:ident = $value:literal),+ $(,)? }) => {
        impl $crate::object_stream::OsField for $ty {
            fn decl() -> $crate::object_stream::TypeDecl {
                $crate::object_stream::TypeDecl::primitive($crate::object_stream::DataType::U32)
            }
            fn write(&self, _w: &mut $crate::object_stream::WriteContext) -> $crate::object_stream::Value {
                $crate::object_stream::Value::U32(match self { $(<$ty>::$variant => $value),+ })
            }
            fn read(
                v: &$crate::object_stream::Value,
                _r: &mut $crate::object_stream::ReadContext,
            ) -> $crate::object_stream::Result<Self> {
                match v {
                    $($crate::object_stream::Value::U32($value) => Ok(<$ty>::$variant),)+
                    _ => Err($crate::object_stream::ObjectStreamError::new(concat!(
                        "Invalid value for ",
                        stringify!($ty)
                    ))),
                }
            }
        }
    };
}
pub use crate::os_enum;

mod fields;
pub use fields::{Color, Double3, Float4, Pointer};
