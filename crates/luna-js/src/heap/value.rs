//! A value in 64 bits.

use std::any::TypeId;
use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use super::{CellBox, Header, Kind, Ref, Trace, VTableOf, release};

/// How a value's 64 bits are read. The same on every target, so that code generated for one
/// reads values as the interpreter does.
///
/// A double is its own bits, and every NaN is stored as [`NAN`](layout::NAN). No canonical
/// double has its top 13 bits set, so the patterns from [`TAGGED`](layout::TAGGED) up are
/// free: their top 16 bits are a tag and the other 48 the tag's payload.
pub mod layout {
    /// The one NaN a value holds.
    pub const NAN: u64 = 0x7FF8_0000_0000_0000;
    /// The first pattern that is not a double.
    pub const TAGGED: u64 = 0xFFF8_0000_0000_0000;
    /// How far a tag is shifted.
    pub const TAG_SHIFT: u32 = 48;
    /// The bits of a tag's payload.
    pub const PAYLOAD: u64 = (1 << TAG_SHIFT) - 1;

    /// The tag of an int32; the payload's low 32 bits are the integer.
    pub const INT32: u64 = 0xFFF8;
    /// The tag of a boolean; the payload is 0 or 1.
    pub const BOOLEAN: u64 = 0xFFF9;
    /// The tag of `null`.
    pub const NULL: u64 = 0xFFFA;
    /// The tag of `undefined`.
    pub const UNDEFINED: u64 = 0xFFFB;
    /// The tag of a binding that is not initialised yet.
    pub const UNINITIALIZED: u64 = 0xFFFC;
    /// The tag of a reference to a cell; the payload is the cell's address.
    pub const CELL: u64 = 0xFFFD;
}

/// A JavaScript value, or one of the engine's own: a number, a boolean, `undefined`, `null`,
/// the marker of a binding not yet initialised, or a reference to a cell.
///
/// A value that refers to a cell owns one of the cell's counts: cloning it takes another and
/// dropping it gives one back.
///
/// A value is neither `Send` nor `Sync`: a count is not atomic, so a value stays on the thread
/// that uses its heap.
#[repr(transparent)]
pub struct Value(Word);

/// A value's 64 bits, held so that a cell's address stays the pointer it was made from: the
/// tag is added to and taken off the pointer, never the pointer rebuilt from an integer.
#[cfg(target_pointer_width = "64")]
mod word {
    use std::ptr;

    use super::{Header, layout};

    /// The 64 bits as one pointer. Values that are not cells are addresses of nothing.
    #[derive(Clone, Copy)]
    #[repr(transparent)]
    pub struct Word(*mut Header);

    impl Word {
        pub const fn from_bits(bits: u64) -> Word {
            Word(ptr::without_provenance_mut(bits as usize))
        }

        pub fn bits(self) -> u64 {
            self.0.addr() as u64
        }

        pub fn from_cell(cell: *mut Header) -> Word {
            Word(cell.map_addr(|address| address | (layout::CELL << layout::TAG_SHIFT) as usize))
        }

        pub fn cell(self) -> *mut Header {
            self.0
                .map_addr(|address| address & layout::PAYLOAD as usize)
        }
    }
}

#[cfg(target_pointer_width = "32")]
mod word {
    use std::ptr;

    use super::{Header, layout};

    /// The 64 bits as their low half, which is the pointer of a cell, and their high half,
    /// which holds the tag; aligned as a 64-bit integer.
    #[derive(Clone, Copy)]
    #[repr(C, align(8))]
    pub struct Word {
        low: *mut Header,
        high: u32,
    }

    impl Word {
        pub const fn from_bits(bits: u64) -> Word {
            Word {
                low: ptr::without_provenance_mut(bits as u32 as usize),
                high: (bits >> 32) as u32,
            }
        }

        pub fn bits(self) -> u64 {
            u64::from(self.high) << 32 | self.low.addr() as u64
        }

        pub fn from_cell(cell: *mut Header) -> Word {
            Word {
                low: cell,
                high: (layout::CELL << (layout::TAG_SHIFT - 32)) as u32,
            }
        }

        pub fn cell(self) -> *mut Header {
            self.low
        }
    }
}

use word::Word;

impl Value {
    const fn from_bits(bits: u64) -> Value {
        Value(Word::from_bits(bits))
    }

    /// `null`.
    pub const NULL: Value = Value::tagged(layout::NULL, 0);
    /// `undefined`.
    pub const UNDEFINED: Value = Value::tagged(layout::UNDEFINED, 0);
    /// What a `let`, `const` or class binding holds before it is initialised.
    pub const UNINITIALIZED: Value = Value::tagged(layout::UNINITIALIZED, 0);

    const fn tagged(tag: u64, payload: u64) -> Value {
        Value::from_bits(tag << layout::TAG_SHIFT | payload)
    }

    fn tag(&self) -> u64 {
        self.bits() >> layout::TAG_SHIFT
    }

    /// The integer `int`, tagged as an int32: the fast path of arithmetic.
    pub fn int32(int: i32) -> Value {
        Value::tagged(layout::INT32, u64::from(int.cast_unsigned()))
    }

    /// `true` or `false`.
    pub fn boolean(boolean: bool) -> Value {
        Value::tagged(layout::BOOLEAN, u64::from(boolean))
    }

    /// The double `number`, as a double even when it is integral. Every NaN becomes the one
    /// canonical NaN.
    pub fn number(number: f64) -> Value {
        let bits = if number.is_nan() {
            layout::NAN
        } else {
            number.to_bits()
        };
        Value::from_bits(bits)
    }

    /// The 64 bits, read as [`layout`] says.
    pub fn bits(&self) -> u64 {
        self.0.bits()
    }

    /// The double, when the value is one. An int32 is not: see [`Value::as_number`].
    pub fn as_double(&self) -> Option<f64> {
        let bits = self.bits();
        (bits < layout::TAGGED).then(|| f64::from_bits(bits))
    }

    /// The int32, when the value is tagged as one.
    pub fn as_int32(&self) -> Option<i32> {
        // The payload's low half: the truncation is the decoding.
        (self.tag() == layout::INT32).then(|| (self.bits() as u32).cast_signed())
    }

    /// The number, when the value is a double or an int32.
    pub fn as_number(&self) -> Option<f64> {
        self.as_double().or_else(|| self.as_int32().map(f64::from))
    }

    /// The boolean, when the value is one.
    pub fn as_boolean(&self) -> Option<bool> {
        (self.tag() == layout::BOOLEAN).then(|| self.bits() & 1 == 1)
    }

    /// Whether the value is `null`.
    pub fn is_null(&self) -> bool {
        self.tag() == layout::NULL
    }

    /// Whether the value is `undefined`.
    pub fn is_undefined(&self) -> bool {
        self.tag() == layout::UNDEFINED
    }

    /// Whether the value marks a binding that is not initialised yet.
    pub fn is_uninitialized(&self) -> bool {
        self.tag() == layout::UNINITIALIZED
    }

    /// A reference to the cell at `header`, owning one of its counts that the caller hands
    /// over.
    pub(super) fn from_cell(header: NonNull<Header>) -> Value {
        Value(Word::from_cell(header.as_ptr()))
    }

    /// The header of the cell the value refers to, when it refers to one.
    pub(super) fn header(&self) -> Option<NonNull<Header>> {
        if self.tag() != layout::CELL {
            return None;
        }
        NonNull::new(self.0.cell())
    }

    /// What kind of cell the value refers to, when it refers to one.
    pub fn kind(&self) -> Option<Kind> {
        // SAFETY: the value owns a count, so its cell is allocated.
        self.header()
            .map(|header| unsafe { header.as_ref() }.vtable.kind)
    }

    /// The value's cell, when the value refers to a cell of payload `T`.
    pub(super) fn cell_of<T: Trace>(&self) -> Option<NonNull<CellBox<T>>> {
        let header = self.header()?;
        // SAFETY: the value owns a count, so its cell is allocated.
        let shared = unsafe { header.as_ref() };
        // The vtable is the one made for `T`, so the cell is a `CellBox<T>`. Most often it is
        // the very table this code names, a compare of addresses; a copy of the table made
        // elsewhere by the compiler is told by its type's identity.
        let ours = std::ptr::eq(shared.vtable, VTableOf::<T>::VTABLE);
        (ours || shared.vtable.type_id == TypeId::of::<T>()).then(|| header.cast())
    }

    /// Whether the value refers to a cell of payload `T`.
    pub fn is<T: Trace>(&self) -> bool {
        self.cell_of::<T>().is_some()
    }

    /// Another reference to the value's cell, when the value refers to a cell of payload `T`.
    pub fn to_ref<T: Trace>(&self) -> Option<Ref<T>> {
        let cell = self.cell_of::<T>()?;
        // SAFETY: the value owns a count, so its cell is allocated.
        unsafe { &(*cell.as_ptr()).header }.retain();
        Some(Ref {
            cell,
            _owns: PhantomData,
        })
    }
}

impl Clone for Value {
    fn clone(&self) -> Value {
        if let Some(header) = self.header() {
            // SAFETY: the value owns a count, so its cell is allocated.
            unsafe { header.as_ref() }.retain();
        }
        Value(self.0)
    }
}

impl Drop for Value {
    fn drop(&mut self) {
        if let Some(header) = self.header() {
            // SAFETY: the value owns a count on an allocated cell, and gives it back once.
            unsafe { release(header) }
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(double) = self.as_double() {
            write!(f, "{double:?}")
        } else if let Some(int) = self.as_int32() {
            write!(f, "{int}")
        } else if let Some(boolean) = self.as_boolean() {
            write!(f, "{boolean}")
        } else if let Some(kind) = self.kind() {
            write!(f, "{kind:?}@{:#x}", self.bits() & layout::PAYLOAD)
        } else if self.is_null() {
            f.write_str("null")
        } else if self.is_undefined() {
            f.write_str("undefined")
        } else {
            f.write_str("uninitialized")
        }
    }
}
