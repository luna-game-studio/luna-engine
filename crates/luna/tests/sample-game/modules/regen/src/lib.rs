//! `game.regen`: the health an entity regains per second, a component of Rust.

luna_abi::layout! {
    /// The health an entity regains per second.
    pub struct Regen = "game.regen::Regen" { per_second: f32 }
}

pub struct RegenModule;

impl luna_abi::HotModule for RegenModule {
    fn load(host: luna_abi::Host) -> Result<(), i32> {
        host.register_component(&Regen::descriptor())?;
        Ok(())
    }

    fn run_chunk(_: u32, _: luna_abi::Chunk<'_>) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }

    fn invoke(_: u32, _: luna_abi::Host, _: &str) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }
}

luna_abi::luna_module!(RegenModule, manifest = "module.toml");
