//! Generational slot storage behind the handles.

use crate::RhiError;

pub(crate) struct Pool<T> {
    kind: &'static str,
    slots: Vec<(u32, Option<T>)>,
    free: Vec<u32>,
}

impl<T> Pool<T> {
    pub fn new(kind: &'static str) -> Self {
        Pool {
            kind,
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
        (slot.0 as u64) << 32 | index as u64
    }

    fn slot(&self, id: u64) -> Option<&(u32, Option<T>)> {
        self.slots
            .get(id as u32 as usize)
            .filter(|s| s.0 == (id >> 32) as u32)
    }

    pub fn get(&self, id: u64) -> Result<&T, RhiError> {
        self.slot(id)
            .and_then(|s| s.1.as_ref())
            .ok_or(RhiError::InvalidHandle(self.kind))
    }

    pub fn get_mut(&mut self, id: u64) -> Result<&mut T, RhiError> {
        let kind = self.kind;
        self.slots
            .get_mut(id as u32 as usize)
            .filter(|s| s.0 == (id >> 32) as u32)
            .and_then(|s| s.1.as_mut())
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
        self.get(id)?;
        let index = id as u32;
        let slot = &mut self.slots[index as usize];
        // Generation 0 is skipped on wrap so a live handle is never 0.
        slot.0 = slot.0.wrapping_add(1).max(1);
        self.free.push(index);
        Ok(slot.1.take().unwrap())
    }
}
