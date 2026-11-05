//! Little endian reading and writing of vehicle state for rollback.

use crate::body::BodyId;
use crate::math::Vec3A;
#[cfg(feature = "double-precision")]
use crate::math::{RVec3, Real};
use crate::shape::SubShapeId;

/// A value with a fixed binary form in the state stream.
pub(crate) trait StateValue: Sized {
    fn write(&self, out: &mut Vec<u8>);
    /// Reads the value, or `None` when `data` is too short (then `data` is left as is).
    fn read(data: &mut &[u8]) -> Option<Self>;
}

fn take<const N: usize>(data: &mut &[u8]) -> Option<[u8; N]> {
    let (head, rest) = data.split_first_chunk::<N>()?;
    *data = rest;
    Some(*head)
}

macro_rules! number {
    ($($t:ty),*) => {$(
        impl StateValue for $t {
            fn write(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
            fn read(data: &mut &[u8]) -> Option<Self> {
                take(data).map(<$t>::from_le_bytes)
            }
        }
    )*};
}
number!(f32, f64, u32, i32);

impl StateValue for Vec3A {
    fn write(&self, out: &mut Vec<u8>) {
        self.to_array().iter().for_each(|v| v.write(out));
    }
    fn read(data: &mut &[u8]) -> Option<Self> {
        let mut copy = *data;
        let v = Vec3A::new(
            f32::read(&mut copy)?,
            f32::read(&mut copy)?,
            f32::read(&mut copy)?,
        );
        *data = copy;
        Some(v)
    }
}

#[cfg(feature = "double-precision")]
impl StateValue for RVec3 {
    fn write(&self, out: &mut Vec<u8>) {
        self.to_array().iter().for_each(|v| v.write(out));
    }
    fn read(data: &mut &[u8]) -> Option<Self> {
        let mut copy = *data;
        let v = RVec3::new(
            Real::read(&mut copy)?,
            Real::read(&mut copy)?,
            Real::read(&mut copy)?,
        );
        *data = copy;
        Some(v)
    }
}

impl StateValue for BodyId {
    fn write(&self, out: &mut Vec<u8>) {
        self.index().write(out);
        self.generation().write(out);
    }
    fn read(data: &mut &[u8]) -> Option<Self> {
        let mut copy = *data;
        let id = BodyId::new(u32::read(&mut copy)?, u32::read(&mut copy)?);
        *data = copy;
        Some(id)
    }
}

impl StateValue for SubShapeId {
    fn write(&self, out: &mut Vec<u8>) {
        self.value().write(out);
    }
    fn read(data: &mut &[u8]) -> Option<Self> {
        u32::read(data).map(SubShapeId::from_value)
    }
}

/// Reads into `value`, leaving it unchanged when the data runs out.
pub(crate) fn read_into<T: StateValue>(data: &mut &[u8], value: &mut T) {
    if let Some(v) = T::read(data) {
        *value = v;
    }
}
