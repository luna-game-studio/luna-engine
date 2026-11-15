//! `game.armor`, an example module of Rust and TypeScript in one crate: armor that takes a share
//! of each hit off.
//!
//! - The Rust part declares the component [`Armor`] and, in [`script`], the function the
//!   TypeScript part calls for each hit, [`script::mitigate`].
//! - The TypeScript part (`armor.ts`) declares `Health` and `Hit` (in Rust [`ts::Health`] and
//!   [`ts::Hit`]), runs the system `game.armor.damage` and the capability `armor.damage.get`, and
//!   exports `absorbed`, which the Rust part calls as [`ts::absorbed`].
//!
//! The build script compiles the TypeScript part into this crate; `luna.script` runs both parts
//! as one module.

luna_abi::layout! {
    /// An entity's armor: it takes `reduction` of each hit off, at most what the TypeScript
    /// part's `absorbed` allows.
    pub struct Armor = "game.armor::Armor" { reduction: f32 }
}

pub mod script;

/// The Rust part's load and unload.
pub struct ArmorRust;

impl luna_abi::HotModule for ArmorRust {
    fn load(host: luna_abi::Host) -> Result<(), i32> {
        host.register_component(&Armor::descriptor())?;
        Ok(())
    }

    fn run_chunk(_: u32, _: luna_abi::Chunk<'_>) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }

    fn invoke(_: u32, _: luna_abi::Host, _: &str) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }
}

luna_abi::luna_module!(ArmorRust, manifest = "armor.luna", script = "armor.ts");
