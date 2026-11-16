//! `game.armor`, an example module of Rust and TypeScript in one crate: armor that takes a share
//! of each hit off.
//!
//! - The Rust part declares the components [`Armor`] and [`Regen`], runs the system
//!   `game.armor.regen`, a hot loop over every regenerating entity's health, and declares in
//!   [`script`] the function the TypeScript part calls for each hit, [`script::mitigate`].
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

luna_abi::layout! {
    /// The health an entity regains per second.
    pub struct Regen = "game.armor::Regen" { per_second: f32 }
}

pub mod script;

/// The Rust part's system: regains health.
const REGEN: u32 = 0;

/// The Rust part's load and its system.
pub struct ArmorRust;

impl luna_abi::HotModule for ArmorRust {
    fn load(host: luna_abi::Host) -> Result<(), i32> {
        host.register_component(&Armor::descriptor())?;
        host.register_component(&Regen::descriptor())?;
        // The TypeScript part's `Health`, which the system writes, registered as it registers it.
        host.register_component(&ts::Health::descriptor())?;
        let regen = luna_abi::System {
            name: "game.armor.regen",
            stage: "fixed",
            query: luna_abi::Query {
                terms: &[
                    luna_abi::Term::Read(Regen::NAME),
                    luna_abi::Term::Write(ts::Health::NAME),
                ],
                ..Default::default()
            },
            ..Default::default()
        };
        host.register_system(&regen.to_json(), REGEN)?;
        Ok(())
    }

    fn run_chunk(system: u32, chunk: luna_abi::Chunk<'_>) -> Result<(), i32> {
        if system != REGEN {
            return Err(luna_abi::status::NOT_FOUND);
        }
        let (dt, _) = chunk.host.chunk_time()?;
        // SAFETY: the query is (`Regen`, `Health`), read and written.
        let (regen, health) =
            unsafe { (chunk.column::<Regen>(0), chunk.column_mut::<ts::Health>(1)) };
        for (h, r) in health.iter_mut().zip(regen) {
            h.current += r.per_second * dt as f32;
        }
        Ok(())
    }

    fn invoke(_: u32, _: luna_abi::Host, _: &str) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }
}

luna_abi::luna_module!(ArmorRust, manifest = "module.toml", script = "armor.ts");
