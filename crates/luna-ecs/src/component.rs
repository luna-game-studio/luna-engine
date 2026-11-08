use crate::Entity;

/// Index of a registered component in one World.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentId(pub u32);

/// Closed set of field kinds a component descriptor can describe.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScalarKind {
    U8,
    U16,
    U32,
    U64,
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
    Bool,
    Entity,
}

impl ScalarKind {
    pub fn size(self) -> u32 {
        use ScalarKind::*;
        match self {
            U8 | I8 | Bool => 1,
            U16 | I16 => 2,
            U32 | I32 | F32 => 4,
            U64 | I64 | F64 | Entity => 8,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDesc {
    pub name: String,
    pub offset: u32,
    pub kind: ScalarKind,
    /// Number of scalars (arrays flatten to `kind` x `count`).
    pub count: u32,
}

/// Layout of a component as seen by Rust, C, hot modules and scripts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentDesc {
    pub name: String,
    pub size: u32,
    pub align: u32,
    pub fields: Vec<FieldDesc>,
}

impl ComponentDesc {
    /// A descriptor without field information (opaque bytes).
    pub fn opaque(name: impl Into<String>, size: u32, align: u32) -> Self {
        ComponentDesc {
            name: name.into(),
            size,
            align,
            fields: Vec::new(),
        }
    }
}

/// A scalar or array of scalars usable as a component field.
pub trait FieldType {
    const KIND: ScalarKind;
    const COUNT: u32;
}

macro_rules! field_types {
    ($($t:ty => $k:ident),*) => { $(impl FieldType for $t { const KIND: ScalarKind = ScalarKind::$k; const COUNT: u32 = 1; })* };
}
field_types!(u8 => U8, u16 => U16, u32 => U32, u64 => U64, i8 => I8, i16 => I16, i32 => I32, i64 => I64,
    f32 => F32, f64 => F64, bool => Bool, Entity => Entity);

/// An entity reference that may be empty: all-zero bytes (a freshly added column) read as `None`.
impl FieldType for Option<Entity> {
    const KIND: ScalarKind = ScalarKind::Entity;
    const COUNT: u32 = 1;
}

impl<T: FieldType, const N: usize> FieldType for [T; N] {
    const KIND: ScalarKind = T::KIND;
    const COUNT: u32 = T::COUNT * N as u32;
}

/// A POD component type.
///
/// # Safety
/// The type must be plain data: `#[repr(C)]`, no pointers or references, valid for any
/// byte pattern produced by copying a valid value, and `descriptor()` must match its layout.
/// Use the [`component!`](crate::component) macro instead of implementing this by hand.
pub unsafe trait Component: Copy + Send + Sync + 'static {
    const NAME: &'static str;
    fn descriptor() -> ComponentDesc;
}

/// Declares a POD component: `#[repr(C)]`, `Copy`, and a descriptor named `<crate>::<Type>`.
#[macro_export]
macro_rules! component {
    ($(#[$m:meta])* $vis:vis struct $name:ident { $($fvis:vis $field:ident : $ty:ty),* $(,)? }) => {
        $(#[$m])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq)]
        $vis struct $name { $($fvis $field: $ty),* }

        unsafe impl $crate::Component for $name {
            const NAME: &'static str = concat!(env!("CARGO_PKG_NAME"), "::", stringify!($name));
            fn descriptor() -> $crate::ComponentDesc {
                $crate::ComponentDesc {
                    name: <Self as $crate::Component>::NAME.to_string(),
                    size: ::core::mem::size_of::<Self>() as u32,
                    align: ::core::mem::align_of::<Self>() as u32,
                    fields: vec![$($crate::FieldDesc {
                        name: stringify!($field).to_string(),
                        offset: ::core::mem::offset_of!($name, $field) as u32,
                        kind: <$ty as $crate::FieldType>::KIND,
                        count: <$ty as $crate::FieldType>::COUNT,
                    }),*],
                }
            }
        }
    };
}
