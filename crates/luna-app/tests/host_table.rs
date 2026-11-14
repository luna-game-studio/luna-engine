//! The host table every module library gets: its functions decode the C arguments and check
//! them before the scope the handle names sees them.

use std::sync::Mutex;

use luna_abi::{Chunk, Host, HotModule, status};
use luna_app::{HostScope, host_table, with_handle};

/// Records the spawns that reach it; every component is 4 bytes.
#[derive(Default)]
struct Spawns(Vec<(Vec<u32>, Vec<u8>)>);

impl HostScope for Spawns {
    fn component_size(&mut self, _: u32) -> Result<usize, i32> {
        Ok(4)
    }

    fn spawn_entity(&mut self, ids: &[u32], data: &[u8]) -> Result<u64, i32> {
        self.0.push((ids.to_vec(), data.to_vec()));
        Ok(7)
    }
}

/// What `Spawner`'s invokes got from `spawn_entity`.
static SPAWNED: Mutex<Vec<Result<u64, i32>>> = Mutex::new(Vec::new());

/// Capability 0 spawns a 4-byte component with 3 bytes, 1 with 4 and 2 with 5.
struct Spawner;

impl HotModule for Spawner {
    fn load(_: Host) -> Result<(), i32> {
        Ok(())
    }

    fn run_chunk(_: u32, _: Chunk<'_>) -> Result<(), i32> {
        Ok(())
    }

    fn invoke(capability: u32, host: Host, _: &str) -> Result<(), i32> {
        let data = [1, 2, 3, 4, 5];
        let data = &data[..3 + capability as usize];
        SPAWNED
            .lock()
            .unwrap()
            .push(host.spawn_entity(&[(9, data)]));
        Ok(())
    }
}

#[test]
fn spawn_entity_refuses_bytes_that_are_not_the_components_sizes() {
    // SAFETY: the table is static; `Spawner`'s load calls nothing.
    unsafe { luna_abi::rt::load::<Spawner>(host_table(), 0) };
    let mut scope = Spawns::default();
    for capability in 0..3 {
        // SAFETY: the arguments are valid for the call.
        with_handle(&mut scope, |run| unsafe {
            luna_abi::rt::invoke::<Spawner>(capability, run, b"{}".as_ptr(), 2)
        });
    }
    let spawned = SPAWNED.lock().unwrap().clone();
    let invalid = Err(status::INVALID);
    assert_eq!(spawned, [invalid, Ok(7), invalid]);
    assert_eq!(scope.0, [(vec![9], vec![1, 2, 3, 4])]);
}
