//! Little endian binary streams, shared by state recording and serialization.
//!
//! Writers implement [`StreamOut`], readers [`StreamIn`]. Values implement [`StreamValue`] and are
//! written with `out.write(&v)` and read back in place with `inp.read(&mut v)`: a validating
//! reader (see `state::StateRecorder`) compares the bytes of the current value with the stream
//! before overwriting it. A reader that runs out of data fails, leaves the value unchanged and
//! keeps failing; callers check [`StreamIn::is_failed`] once at the end.

use crate::math::{DVec3, Mat3A, Quat, Vec3, Vec3A, Vec4};

/// Something bytes can be written to.
pub trait StreamOut {
    fn write_bytes(&mut self, bytes: &[u8]);
}

/// Something bytes can be read from.
pub trait StreamIn {
    /// Fills `bytes` from the stream. On input `bytes` holds the current value, which a validating
    /// stream compares with the stream. When the stream is out of data, `bytes` is left as is.
    fn read_bytes(&mut self, bytes: &mut [u8]);
    /// True once a read ran out of data.
    fn is_failed(&self) -> bool;
    /// True when everything has been read.
    fn is_eof(&self) -> bool;

    /// True when every float the stream holds must be finite, as in recorded simulation state:
    /// reading a float that is not then fails the stream. False by default.
    fn requires_finite_floats(&self) -> bool {
        false
    }

    /// Fails the stream because a value read from it is invalid. Streams that never require
    /// finite floats need not support it.
    fn fail(&mut self) {}
}

/// A value with a fixed binary form.
pub trait StreamValue {
    fn write_to(&self, out: &mut dyn StreamOut);
    fn read_from(&mut self, inp: &mut dyn StreamIn);
}

impl dyn StreamOut + '_ {
    pub fn write<T: StreamValue + ?Sized>(&mut self, value: &T) {
        value.write_to(self);
    }
}

impl dyn StreamIn + '_ {
    /// Reads `value` in place (a validating stream checks it first).
    pub fn read<T: StreamValue + ?Sized>(&mut self, value: &mut T) {
        value.read_from(self);
    }

    /// Reads a new value.
    pub fn read_value<T: StreamValue + Default>(&mut self) -> T {
        let mut v = T::default();
        v.read_from(self);
        v
    }
}

impl StreamOut for Vec<u8> {
    fn write_bytes(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

/// Reads from a byte slice.
#[derive(Clone, Debug)]
pub struct StreamReader<'a> {
    data: &'a [u8],
    failed: bool,
}

impl<'a> StreamReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            failed: false,
        }
    }

    /// The bytes not read yet.
    pub fn remaining(&self) -> &'a [u8] {
        self.data
    }
}

impl StreamIn for StreamReader<'_> {
    fn read_bytes(&mut self, bytes: &mut [u8]) {
        if self.failed || self.data.len() < bytes.len() {
            self.failed = true;
            return;
        }
        let (head, rest) = self.data.split_at(bytes.len());
        bytes.copy_from_slice(head);
        self.data = rest;
    }

    fn is_failed(&self) -> bool {
        self.failed
    }

    fn is_eof(&self) -> bool {
        self.data.is_empty()
    }
}

macro_rules! primitive {
    ($($t:ty),*) => {$(
        impl StreamValue for $t {
            fn write_to(&self, out: &mut dyn StreamOut) {
                out.write_bytes(&self.to_le_bytes());
            }
            fn read_from(&mut self, inp: &mut dyn StreamIn) {
                let mut b = self.to_le_bytes();
                inp.read_bytes(&mut b);
                *self = <$t>::from_le_bytes(b);
            }
        }
    )*};
}
primitive!(u8, u16, u32, u64, i8, i16, i32, i64);

macro_rules! float {
    ($($t:ty),*) => {$(
        impl StreamValue for $t {
            fn write_to(&self, out: &mut dyn StreamOut) {
                out.write_bytes(&self.to_le_bytes());
            }
            fn read_from(&mut self, inp: &mut dyn StreamIn) {
                let mut b = self.to_le_bytes();
                inp.read_bytes(&mut b);
                *self = <$t>::from_le_bytes(b);
                if !self.is_finite() && inp.requires_finite_floats() {
                    inp.fail();
                }
            }
        }
    )*};
}
float!(f32, f64);

impl StreamValue for bool {
    fn write_to(&self, out: &mut dyn StreamOut) {
        out.write_bytes(&[*self as u8]);
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        let mut b = [*self as u8];
        inp.read_bytes(&mut b);
        *self = b[0] != 0;
    }
}

impl<T: StreamValue, const N: usize> StreamValue for [T; N] {
    fn write_to(&self, out: &mut dyn StreamOut) {
        self.iter().for_each(|v| v.write_to(out));
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        self.iter_mut().for_each(|v| v.read_from(inp));
    }
}

/// A length (`u32`) followed by the elements. Reading stops at the first failure, so corrupt
/// lengths cannot allocate more than the stream holds.
impl<T: StreamValue + Default> StreamValue for Vec<T> {
    fn write_to(&self, out: &mut dyn StreamOut) {
        (self.len() as u32).write_to(out);
        self.iter().for_each(|v| v.write_to(out));
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        let mut len = self.len() as u32;
        len.read_from(inp);
        let len = len as usize;
        if inp.is_failed() {
            return;
        }
        self.truncate(len);
        for i in 0..len {
            if i == self.len() {
                self.push(T::default());
            }
            self[i].read_from(inp);
            if inp.is_failed() {
                self.truncate(i);
                return;
            }
        }
    }
}

impl StreamValue for String {
    fn write_to(&self, out: &mut dyn StreamOut) {
        (self.len() as u32).write_to(out);
        out.write_bytes(self.as_bytes());
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        let mut len = self.len() as u32;
        len.read_from(inp);
        // Read in chunks so a corrupt length fails instead of allocating.
        let (mut left, mut bytes, mut chunk) = (len as usize, Vec::new(), [0u8; 256]);
        while left > 0 && !inp.is_failed() {
            let n = left.min(chunk.len());
            inp.read_bytes(&mut chunk[..n]);
            bytes.extend_from_slice(&chunk[..n]);
            left -= n;
        }
        if !inp.is_failed() {
            *self = String::from_utf8(bytes).unwrap_or_default();
        }
    }
}

macro_rules! floats {
    ($t:ty, $n:literal, $elem:ty) => {
        impl StreamValue for $t {
            fn write_to(&self, out: &mut dyn StreamOut) {
                let a: [$elem; $n] = (*self).into();
                a.write_to(out);
            }
            fn read_from(&mut self, inp: &mut dyn StreamIn) {
                let mut a: [$elem; $n] = (*self).into();
                a.read_from(inp);
                *self = a.into();
            }
        }
    };
}
floats!(Vec3, 3, f32);
floats!(Vec3A, 3, f32);
floats!(Vec4, 4, f32);
floats!(DVec3, 3, f64);

impl StreamValue for Quat {
    fn write_to(&self, out: &mut dyn StreamOut) {
        self.to_array().write_to(out);
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        let mut a = self.to_array();
        a.read_from(inp);
        *self = Quat::from_array(a);
    }
}

impl StreamValue for Mat3A {
    fn write_to(&self, out: &mut dyn StreamOut) {
        self.to_cols_array().write_to(out);
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        let mut a = self.to_cols_array();
        a.read_from(inp);
        *self = Mat3A::from_cols_array(&a);
    }
}

impl StreamValue for glam::Mat4 {
    fn write_to(&self, out: &mut dyn StreamOut) {
        self.to_cols_array().write_to(out);
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        let mut a = self.to_cols_array();
        a.read_from(inp);
        *self = glam::Mat4::from_cols_array(&a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip_in_little_endian() {
        let mut out = Vec::new();
        let o: &mut dyn StreamOut = &mut out;
        o.write(&0x0102_0304u32);
        o.write(&true);
        o.write(&Vec3A::new(1.0, 2.0, 3.0));
        o.write(&vec![1.5f32, -2.0]);
        o.write(&String::from("luna"));
        assert_eq!(&out[..5], &[4, 3, 2, 1, 1]);
        assert_eq!(out.len(), 4 + 1 + 12 + 4 + 8 + 4 + 4);

        let mut r = StreamReader::new(&out);
        let i: &mut dyn StreamIn = &mut r;
        assert_eq!(i.read_value::<u32>(), 0x0102_0304);
        assert!(i.read_value::<bool>());
        assert_eq!(i.read_value::<Vec3A>(), Vec3A::new(1.0, 2.0, 3.0));
        assert_eq!(i.read_value::<Vec<f32>>(), vec![1.5, -2.0]);
        assert_eq!(i.read_value::<String>(), "luna");
        assert!(i.is_eof() && !i.is_failed());
    }

    #[test]
    fn reading_past_the_end_fails_and_keeps_the_value() {
        let data = [1u8, 0, 0, 0, 7];
        let mut r = StreamReader::new(&data);
        let i: &mut dyn StreamIn = &mut r;
        assert_eq!(i.read_value::<u32>(), 1);
        let mut v = 9u32;
        i.read(&mut v);
        assert!(i.is_failed());
        assert_eq!(v, 9);
    }

    #[test]
    fn a_corrupt_length_fails_without_allocating_it() {
        let data = [0xff, 0xff, 0xff, 0x7f, 1, 2, 3, 4];
        let mut r = StreamReader::new(&data);
        let i: &mut dyn StreamIn = &mut r;
        let v: Vec<u32> = i.read_value();
        assert!(i.is_failed());
        assert_eq!(v, vec![0x0403_0201]);
        let mut r = StreamReader::new(&data);
        let s: String = (&mut r as &mut dyn StreamIn).read_value();
        assert!(r.is_failed() && s.is_empty());
    }
}
