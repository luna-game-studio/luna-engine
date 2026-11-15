//! The Rust functions the TypeScript part calls, which it imports from "t.edges/rust".

use luna_abi::{Host, status};

use crate::{Wide, ts};

/// `x`. At 7 a host call fails first and is handled; a negative `x` is `INVALID`.
pub fn checked(host: Host, x: f64) -> Result<f64, i32> {
    if x == 7.0 {
        let _ = host.get(0, 0, &mut [0u8; 4]);
        return Ok(x);
    }
    if x < 0.0 {
        return Err(status::INVALID);
    }
    Ok(x)
}

/// The TypeScript part's `strict` of `x`.
pub fn guarded(host: Host, x: f64) -> Result<f64, i32> {
    ts::strict(host, x)
}

/// The TypeScript part's `label` of `x`.
pub fn labelled(host: Host, x: f64) -> Result<f64, i32> {
    ts::label(host, x)
}

/// The TypeScript part's `partial` of `x`.
pub fn ended(host: Host, x: f64) -> Result<f64, i32> {
    ts::partial(host, x)
}

/// The TypeScript part's `owner` of `x`, as a number.
pub fn owned(host: Host, x: f64) -> Result<f64, i32> {
    ts::owner(host, x).map(|e| e as f64)
}

/// The TypeScript part's `deep` of `n`, which calls this again.
pub fn bounce(host: Host, n: f64) -> Result<f64, i32> {
    ts::deep(host, n)
}

/// Parameters named as the binding's own names are.
pub fn zoom(view: f64, rust: f64, r#type: f64) -> f64 {
    view * 2.0 + rust + r#type
}

/// A function named as one of the binding's own names is.
pub fn registered(x: f64) -> f64 {
    x
}

/// `w`'s 64-bit field as a number.
pub fn widest(w: Wide) -> f64 {
    w.big as f64
}
