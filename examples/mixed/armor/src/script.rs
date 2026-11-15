//! The Rust functions the TypeScript part calls, which it imports from "game.armor/rust".

use luna_abi::{Host, status};

use crate::{Armor, ts};

/// The damage a hit of `amount` does through `armor`: `amount` less the share of it that the
/// TypeScript part's `absorbed` says the armor takes off. A negative or non-finite `amount` is
/// `INVALID`.
pub fn mitigate(host: Host, armor: Armor, amount: f32) -> Result<f32, i32> {
    if !(amount.is_finite() && amount >= 0.0) {
        return Err(status::INVALID);
    }
    let share = ts::absorbed(host, f64::from(armor.reduction))?;
    Ok(amount * (1.0 - share as f32))
}
