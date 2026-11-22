//! The Rust functions the script part calls, which it imports from "game.armor/rust", and the
//! functions of the script part they call back.

use luna_abi::{Host, status};

use crate::{Armor, ts};

luna_abi::script_exports! {
    /// The share of a hit armor of `reduction` takes off: at most 0.9.
    fn absorbed(reduction: f64) -> f64;
}

/// The damage a hit of `amount` does through `armor`: `amount` less the share of it that the
/// script part's `absorbed` says the armor takes off. A negative or non-finite `amount` is
/// `INVALID`.
pub fn mitigate(host: Host, armor: Armor, amount: f32) -> Result<f32, i32> {
    if !(amount.is_finite() && amount >= 0.0) {
        return Err(status::INVALID);
    }
    let share = ts::absorbed(host, f64::from(armor.reduction))?;
    Ok(amount * (1.0 - share as f32))
}
