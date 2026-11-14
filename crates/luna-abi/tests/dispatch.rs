//! Where `luna_module!`'s entry points send a system's chunk: the module's own `run_chunk`, or
//! the compiled table of a library compiled from a script module's TypeScript.

use luna_abi::{COMPILED_IDS, Chunk, Compiled, Host, HotModule, status};

/// A hot module whose system ids start at `COMPILED_IDS`: it answers each with its id.
struct High;

impl HotModule for High {
    fn load(_: Host) -> Result<(), i32> {
        Ok(())
    }

    fn run_chunk(system: u32, _: Chunk<'_>) -> Result<(), i32> {
        if system == COMPILED_IDS + 1 {
            Ok(())
        } else {
            Err(status::INVALID)
        }
    }

    fn invoke(_: u32, _: Host, _: &str) -> Result<(), i32> {
        Ok(())
    }
}

fn run(compiled: Option<&Compiled>, system: u32) -> i32 {
    let (entities, columns) = ([0u64; 0], [std::ptr::null_mut::<u8>(); 0]);
    // SAFETY: an empty chunk.
    unsafe {
        luna_abi::rt::run_chunk::<High>(
            compiled,
            system,
            0,
            0,
            entities.as_ptr(),
            columns.as_ptr(),
            0,
        )
    }
}

#[test]
fn a_module_without_a_compiled_table_runs_every_system_id_itself() {
    assert_eq!(run(None, COMPILED_IDS + 1), status::OK);
}

#[test]
fn a_compiled_table_runs_the_ids_from_compiled_ids_up() {
    fn compiled(system: u32, _: Chunk<'_>) -> Result<(), i32> {
        if system == COMPILED_IDS + 1 {
            Err(status::LIMIT)
        } else {
            Ok(())
        }
    }
    fn call(_: u32, _: Host, _: &[u8], _: &mut [u8]) -> Result<usize, i32> {
        Ok(0)
    }
    let table = Compiled {
        description: "{}",
        run_chunk: compiled,
        call,
    };
    assert_eq!(run(Some(&table), COMPILED_IDS + 1), status::LIMIT);
    assert_eq!(run(Some(&table), 7), status::INVALID);
}
