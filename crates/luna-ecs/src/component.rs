use crate::Entity;

/// Index of a registered component in one Registry.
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
    pub hint: FieldHint,
}

/// A unit a number field is measured in, named as the text format writes it.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    Mm,
    Cm,
    M,
    Km,
    G,
    Kg,
    Ms,
    S,
    Min,
    Rad,
    Deg,
    Turn,
    Px,
    MPerS,
    RadPerS,
    DegPerS,
    Percent,
}

impl Unit {
    /// Every unit with its name, in discriminant order.
    pub const ALL: [(Unit, &'static str); 17] = {
        use Unit::*;
        [
            (Mm, "mm"),
            (Cm, "cm"),
            (M, "m"),
            (Km, "km"),
            (G, "g"),
            (Kg, "kg"),
            (Ms, "ms"),
            (S, "s"),
            (Min, "min"),
            (Rad, "rad"),
            (Deg, "deg"),
            (Turn, "turn"),
            (Px, "px"),
            (MPerS, "m/s"),
            (RadPerS, "rad/s"),
            (DegPerS, "deg/s"),
            (Percent, "%"),
        ]
    };

    pub fn name(self) -> &'static str {
        Self::ALL[self as usize].1
    }

    pub fn from_name(name: &str) -> Option<Unit> {
        Self::ALL.iter().find(|(_, n)| *n == name).map(|(u, _)| *u)
    }
}

/// What a field means beyond its kind and count; text files and agents read and write by it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FieldHint {
    #[default]
    None,
    /// A float or integer measured in this unit.
    Unit(Unit),
    /// An integer holding one of these named values, ascending.
    Values(Vec<(String, u64)>),
    /// An integer holding a set of these named one-bit masks, ascending.
    Flags(Vec<(String, u64)>),
    /// 3 or 4 floats: a colour, linear or sRGB-encoded; alpha is never encoded.
    Color { linear: bool },
    /// `u32`s holding symbols of the Registry.
    Symbol,
}

impl FieldDesc {
    /// Whether the hint can describe this field's kind and count.
    pub(crate) fn hint_fits(&self) -> bool {
        use ScalarKind::*;
        let float = matches!(self.kind, F32 | F64);
        let signed = matches!(self.kind, I8 | I16 | I32 | I64);
        let int = signed || matches!(self.kind, U8 | U16 | U32 | U64);
        // Names are words of the text format; values ascend, fit the kind and, for flags, are bits.
        let named = |pairs: &[(String, u64)], bits: bool| {
            let width = self.kind.size() * 8 - signed as u32;
            let word = |n: &str| {
                let mut c = n.chars();
                c.next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !["true", "false", "none", "inf", "nan"].contains(&n)
            };
            let mut names = std::collections::HashSet::new();
            int && pairs.windows(2).all(|w| w[0].1 < w[1].1)
                && pairs.iter().all(|(n, v)| {
                    word(n)
                        && names.insert(n)
                        && v.checked_shr(width).unwrap_or(0) == 0
                        && (!bits || v.is_power_of_two())
                })
        };
        match &self.hint {
            FieldHint::None => true,
            FieldHint::Unit(_) => int || float,
            FieldHint::Values(v) => named(v, false),
            FieldHint::Flags(v) => named(v, true),
            FieldHint::Color { .. } => float && matches!(self.count, 3 | 4),
            FieldHint::Symbol => self.kind == U32,
        }
    }
}

/// What the Registry and the generic access paths allow on a component, as a bit set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ComponentFlags(pub u32);

impl ComponentFlags {
    pub const NONE: Self = Self(0);
    /// Written by its owner only; generic writes (`ecs.set`) are refused.
    pub const OUTPUT: Self = Self(1);
    /// Changed only through a core API; generic writes are refused.
    pub const MANAGED: Self = Self(2);
    /// Left out of snapshots: caches and per-frame outputs.
    pub const TRANSIENT: Self = Self(4);
    /// Simulated state kept in rollback history.
    pub const ROLLBACK: Self = Self(8);

    /// Every flag with its descriptor name.
    pub const NAMED: [(Self, &'static str); 4] = [
        (Self::OUTPUT, "output"),
        (Self::MANAGED, "managed"),
        (Self::TRANSIENT, "transient"),
        (Self::ROLLBACK, "rollback"),
    ];

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOr for ComponentFlags {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        self.union(other)
    }
}

/// Layout of a component as seen by Rust, C, hot modules and scripts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComponentDesc {
    pub name: String,
    pub size: u32,
    pub align: u32,
    pub fields: Vec<FieldDesc>,
    /// The value a component gets when fields are not given: `size` bytes, or empty for zeros.
    pub default: Vec<u8>,
    pub flags: ComponentFlags,
}

impl ComponentDesc {
    /// A descriptor without field information (opaque bytes).
    pub fn opaque(name: impl Into<String>, size: u32, align: u32) -> Self {
        ComponentDesc {
            name: name.into(),
            size,
            align,
            ..Default::default()
        }
    }

    /// `size` bytes of the default value.
    pub fn default_bytes(&self) -> Vec<u8> {
        if self.default.is_empty() {
            vec![0; self.size as usize]
        } else {
            self.default.clone()
        }
    }

    /// Same name, size, alignment and fields; defaults and flags may differ.
    pub fn same_layout(&self, other: &ComponentDesc) -> bool {
        (&self.name, self.size, self.align, &self.fields)
            == (&other.name, other.size, other.align, &other.fields)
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

/// Runtime support for [`component!`]; not part of the public API.
#[doc(hidden)]
pub mod __private {
    use super::FieldDesc;

    /// Picks `T::default()` when `T: Default` and `None` otherwise: method lookup on
    /// `&Probe<T>` tries [`ViaDefault`] (on `Probe<T>`) before [`NoDefault`] (on `&Probe<T>`).
    pub struct Probe<T>(pub core::marker::PhantomData<T>);

    pub trait ViaDefault<T> {
        fn value(&self) -> Option<T>;
    }

    impl<T: Default> ViaDefault<T> for Probe<T> {
        fn value(&self) -> Option<T> {
            Some(T::default())
        }
    }

    pub trait NoDefault<T> {
        fn value(&self) -> Option<T>;
    }

    impl<T> NoDefault<T> for &Probe<T> {
        fn value(&self) -> Option<T> {
            None
        }
    }

    /// The bytes of `v`'s fields at their offsets, zeros in between (padding is never read).
    pub fn field_bytes<T>(v: &T, fields: &[FieldDesc]) -> Vec<u8> {
        let mut out = vec![0u8; size_of::<T>()];
        for f in fields {
            let (at, n) = (f.offset as usize, (f.kind.size() * f.count) as usize);
            // SAFETY: the descriptor's fields are initialized scalars inside `T`.
            let src =
                unsafe { std::slice::from_raw_parts((v as *const T as *const u8).add(at), n) };
            out[at..at + n].copy_from_slice(src);
        }
        out
    }
}

/// Declares a POD component: `#[repr(C)]`, `Copy`, and a descriptor named `<crate>::<Type>`.
/// The descriptor's default is the type's `Default` value if it has one. Flags follow the
/// struct: `component! { pub struct Pose { .. } flags: OUTPUT | TRANSIENT }`. A field may carry
/// one hint: `#[unit(kg)]`, `#[values(static = 0, dynamic = 2)]`, `#[flags(contacts = 1)]`,
/// `#[color(linear)]`, `#[color(srgb)]` or `#[symbol]`.
/// Add `name: "crate::Type"` to keep the stored name when a component moves crates.
#[macro_export]
macro_rules! component {
    ($(#[$m:meta])* $vis:vis struct $name:ident {
        $($(#[$hint:ident $(($($arg:tt)*))?])? $fvis:vis $field:ident : $ty:ty),* $(,)?
     }
     $(flags: $($flag:ident)|+)?
     $(name: $stored_name:literal)?) => {
        $(#[$m])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq)]
        $vis struct $name { $($fvis $field: $ty),* }

        unsafe impl $crate::Component for $name {
            const NAME: &'static str = $crate::component!(@name $name $(, $stored_name)?);
            fn descriptor() -> $crate::ComponentDesc {
                #[allow(unused_imports)]
                use $crate::__private::{NoDefault, ViaDefault};
                let fields = vec![$($crate::FieldDesc {
                    name: stringify!($field).to_string(),
                    offset: ::core::mem::offset_of!($name, $field) as u32,
                    kind: <$ty as $crate::FieldType>::KIND,
                    count: <$ty as $crate::FieldType>::COUNT,
                    hint: $crate::__field_hint!($($hint $(($($arg)*))?)?),
                }),*];
                let probe = $crate::__private::Probe::<$name>(::core::marker::PhantomData);
                let default = (&probe)
                    .value()
                    .map_or_else(Vec::new, |v| $crate::__private::field_bytes(&v, &fields));
                $crate::ComponentDesc {
                    name: <Self as $crate::Component>::NAME.to_string(),
                    size: ::core::mem::size_of::<Self>() as u32,
                    align: ::core::mem::align_of::<Self>() as u32,
                    fields,
                    default,
                    flags: $crate::ComponentFlags::NONE $($(.union($crate::ComponentFlags::$flag))+)?,
                }
            }
        }
    };
    (@name $name:ident, $stored_name:literal) => { $stored_name };
    (@name $name:ident) => { concat!(env!("CARGO_PKG_NAME"), "::", stringify!($name)) };
}

/// The [`FieldHint`] of a `component!` field attribute; not part of the public API.
#[doc(hidden)]
#[macro_export]
macro_rules! __field_hint {
    () => { $crate::FieldHint::None };
    (unit($($u:tt)+)) => {
        $crate::FieldHint::Unit(
            $crate::Unit::from_name(&stringify!($($u)+).replace(' ', ""))
                .expect(concat!("unknown unit ", stringify!($($u)+))),
        )
    };
    (values($($n:ident = $v:expr),* $(,)?)) => {
        $crate::FieldHint::Values(vec![$((stringify!($n).to_string(), $v as u64)),*])
    };
    (flags($($n:ident = $v:expr),* $(,)?)) => {
        $crate::FieldHint::Flags(vec![$((stringify!($n).to_string(), $v as u64)),*])
    };
    (color(linear)) => { $crate::FieldHint::Color { linear: true } };
    (color(srgb)) => { $crate::FieldHint::Color { linear: false } };
    (symbol) => { $crate::FieldHint::Symbol };
}
