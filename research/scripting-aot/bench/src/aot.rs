//! What generated code calls: typed-array loads and stores with JavaScript's semantics (an
//! index outside the view reads `undefined`, which arithmetic sees as NaN, and a store there
//! does nothing; stores convert as typed arrays do), JavaScript's `Math` functions whose
//! results ECMA-262 fixes, and the chunk's host calls.

/// A view's column: `len` rows of `stride` bytes from `base`.
#[derive(Clone, Copy)]
pub struct Col {
    pub base: *mut u8,
    pub len: usize,
    pub stride: usize,
}

impl Col {
    #[inline(always)]
    fn at(self, i: i64, off: usize) -> Option<*mut u8> {
        // SAFETY: a row inside the column.
        ((i as u64) < self.len as u64)
            .then(|| unsafe { self.base.add(i as usize * self.stride + off) })
    }

    #[inline(always)]
    pub fn f32(self, i: i64, off: usize) -> f64 {
        // SAFETY: `at` checked the row; fields are aligned.
        self.at(i, off)
            .map_or(f64::NAN, |p| unsafe { (p as *const f32).read() } as f64)
    }

    #[inline(always)]
    pub fn set_f32(self, i: i64, off: usize, v: f64) {
        if let Some(p) = self.at(i, off) {
            // SAFETY: as above.
            unsafe { (p as *mut f32).write(v as f32) }
        }
    }

    #[inline(always)]
    pub fn u32(self, i: i64, off: usize) -> f64 {
        // SAFETY: as above.
        self.at(i, off)
            .map_or(f64::NAN, |p| unsafe { (p as *const u32).read() } as f64)
    }

    #[inline(always)]
    pub fn set_u32(self, i: i64, off: usize, v: f64) {
        if let Some(p) = self.at(i, off) {
            // SAFETY: as above.
            unsafe { (p as *mut u32).write(to_uint32(v)) }
        }
    }

    /// The byte of element `row * (stride / 4) + off / 4` of the column's 4-byte view, the
    /// element a typed-array accessor reads for a row that is not an integer.
    #[inline(always)]
    fn elem(self, row: f64, off: usize) -> Option<*mut u8> {
        let e = index(row * (self.stride / 4) as f64 + (off / 4) as f64);
        // SAFETY: an element inside the column.
        ((e as u64) < (self.len * self.stride / 4) as u64)
            .then(|| unsafe { self.base.add(e as usize * 4) })
    }

    pub fn f32_at(self, row: f64, off: usize) -> f64 {
        // SAFETY: `elem` checked the element.
        self.elem(row, off)
            .map_or(f64::NAN, |p| unsafe { (p as *const f32).read() } as f64)
    }

    pub fn set_f32_at(self, row: f64, off: usize, v: f64) {
        if let Some(p) = self.elem(row, off) {
            // SAFETY: as above.
            unsafe { (p as *mut f32).write(v as f32) }
        }
    }

    pub fn u32_at(self, row: f64, off: usize) -> f64 {
        // SAFETY: as above.
        self.elem(row, off)
            .map_or(f64::NAN, |p| unsafe { (p as *const u32).read() } as f64)
    }

    pub fn set_u32_at(self, row: f64, off: usize, v: f64) {
        if let Some(p) = self.elem(row, off) {
            // SAFETY: as above.
            unsafe { (p as *mut u32).write(to_uint32(v)) }
        }
    }

    /// An `entity` field: two u32s, low then high, as one number.
    #[inline(always)]
    pub fn entity(self, i: i64, off: usize) -> f64 {
        // SAFETY: as above.
        self.at(i, off).map_or(f64::NAN, |p| unsafe {
            (p as *const u32).read() as f64 + (p as *const u32).add(1).read() as f64 * 4294967296.0
        })
    }
}

/// A number used as an index: itself if it is an integer in `0..2^53`, else an index no view
/// has (a typed array reads `undefined` there and ignores stores).
#[inline(always)]
pub fn index(v: f64) -> i64 {
    if v.fract() == 0.0 && (0.0..9007199254740992.0).contains(&v) {
        v as i64
    } else {
        -1
    }
}

/// Element `i` of a `Float64Array`'s elements (`undefined`, NaN to arithmetic, outside it).
#[inline(always)]
pub fn arr_get(a: (*mut f64, usize), i: i64) -> f64 {
    // SAFETY: an element inside the array.
    if (i as u64) < a.1 as u64 {
        unsafe { a.0.add(i as usize).read() }
    } else {
        f64::NAN
    }
}

/// Stores element `i`; a store outside the array does nothing.
#[inline(always)]
pub fn arr_set(a: (*mut f64, usize), i: i64, v: f64) {
    if (i as u64) < a.1 as u64 {
        // SAFETY: as above.
        unsafe { a.0.add(i as usize).write(v) }
    }
}

/// ECMA-262 ToUint32.
#[inline(always)]
pub fn to_uint32(v: f64) -> u32 {
    if v.is_finite() {
        v.trunc().rem_euclid(4294967296.0) as u32
    } else {
        0
    }
}

/// `Math.max(a, b)`: NaN if either is, +0 over -0.
#[inline(always)]
pub fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else if a > b {
        a
    } else {
        b
    }
}

/// `Math.min(a, b)`: NaN if either is, -0 over +0.
#[inline(always)]
pub fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

/// `a % b` as JavaScript computes it (the sign of `a`, -0 kept), through an integer division
/// when both are integers below 2^53: `f64 %` is a libm `fmod` call, about 8 ns.
#[inline(always)]
pub fn rem(a: f64, b: f64) -> f64 {
    const M: f64 = 9007199254740992.0;
    if a.fract() == 0.0 && b.fract() == 0.0 && a.abs() < M && b.abs() < M && b != 0.0 {
        let r = (a as i64 % b as i64) as f64;
        if r == 0.0 && a.is_sign_negative() {
            -0.0
        } else {
            r
        }
    } else {
        a % b
    }
}

/// JavaScript truthiness of a number.
#[inline(always)]
pub fn truthy(v: f64) -> bool {
    v != 0.0 && !v.is_nan()
}

/// `chunk.get(e, C)`: the row of entity `e`'s component `id`, if it has one.
#[inline(always)]
pub fn get(e: f64, id: u32) -> Option<*const u8> {
    crate::host_get(e, id).map(|b| b.as_ptr())
}

/// A field of a row from [`get`].
#[inline(always)]
pub fn row_f32(row: *const u8, off: usize) -> f64 {
    // SAFETY: a component's bytes; fields are aligned.
    unsafe { (row.add(off) as *const f32).read() as f64 }
}

/// Writes a record field for `chunk.send`, converting as the runtime's setters do.
pub fn put_f32(rec: &mut [u8], off: usize, v: f64) {
    rec[off..off + 4].copy_from_slice(&(v as f32).to_le_bytes());
}

pub fn put_u32(rec: &mut [u8], off: usize, v: f64) {
    rec[off..off + 4].copy_from_slice(&to_uint32(v).to_le_bytes());
}

/// An `entity` field: `v % 2^32` and `floor(v / 2^32)`, each stored as a u32.
pub fn put_entity(rec: &mut [u8], off: usize, v: f64) {
    put_u32(rec, off, v % 4294967296.0);
    put_u32(rec, off + 4, (v / 4294967296.0).floor());
}

/// A field of an event record from `chunk.events`.
#[inline(always)]
pub fn rec_f32(records: &[u8], size: usize, i: i64, off: usize) -> f64 {
    if (i as u64) < (records.len() / size) as u64 {
        let at = i as usize * size + off;
        f32::from_le_bytes(records[at..at + 4].try_into().unwrap()) as f64
    } else {
        f64::NAN
    }
}
