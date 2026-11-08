//! Generational slot storage behind the handles.
//!
//! A handle's bits: low 32 the slot index, then 16 the slot's generation (never 0), then 16 the
//! pool's epoch. Every pool draws a fresh epoch, so a handle from another device's pool, live or
//! dropped, does not validate.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::RhiError;

static EPOCHS: AtomicU64 = AtomicU64::new(0);

const MAX_GENERATION: u16 = u16::MAX;

pub(crate) struct Pool<T> {
    kind: &'static str,
    epoch: u64,
    slots: Vec<(u16, Option<T>)>,
    free: Vec<u32>,
}

impl<T> Pool<T> {
    pub fn new(kind: &'static str) -> Self {
        Pool {
            kind,
            epoch: EPOCHS.fetch_add(1, Ordering::Relaxed) as u16 as u64,
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    pub fn insert(&mut self, value: T) -> u64 {
        let index = match self.free.pop() {
            Some(i) => i,
            None => {
                self.slots.push((1, None));
                self.slots.len() as u32 - 1
            }
        };
        let slot = &mut self.slots[index as usize];
        slot.1 = Some(value);
        self.epoch << 48 | (slot.0 as u64) << 32 | index as u64
    }

    fn index(&self, id: u64) -> Option<usize> {
        let index = id as u32 as usize;
        let live = id >> 48 == self.epoch
            && self.slots.get(index)?.0 == (id >> 32) as u16
            && self.slots[index].1.is_some();
        live.then_some(index)
    }

    pub fn get(&self, id: u64) -> Result<&T, RhiError> {
        self.index(id)
            .and_then(|i| self.slots[i].1.as_ref())
            .ok_or(RhiError::InvalidHandle(self.kind))
    }

    pub fn get_mut(&mut self, id: u64) -> Result<&mut T, RhiError> {
        let kind = self.kind;
        self.index(id)
            .and_then(|i| self.slots[i].1.as_mut())
            .ok_or(RhiError::InvalidHandle(kind))
    }

    /// Takes every live value out, for backend teardown.
    #[cfg_attr(
        not(all(feature = "vulkan", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub fn drain(&mut self) -> impl Iterator<Item = T> + '_ {
        self.slots.iter_mut().filter_map(|s| s.1.take())
    }

    pub fn remove(&mut self, id: u64) -> Result<T, RhiError> {
        let index = self.index(id).ok_or(RhiError::InvalidHandle(self.kind))?;
        let slot = &mut self.slots[index];
        // A slot whose generation runs out is retired, so a stale handle never aliases.
        if slot.0 < MAX_GENERATION {
            slot.0 += 1;
            self.free.push(index as u32);
        }
        Ok(slot.1.take().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handle_is_never_zero() {
        let mut pool = Pool::new("test");
        for _ in 0..3 {
            let id = pool.insert(());
            assert_ne!(id, 0);
            pool.remove(id).unwrap();
        }
    }
}
