//! The Rust functions the script part calls, which it imports from "t.edges/rust", and the
//! functions of the script part they call back.

use luna_abi::{Host, status};

use crate::{Wide, ts};

luna_abi::script_exports! {
    /// `n` calls deep through the Rust part's `bounce`.
    fn deep(n: f64) -> f64;
    /// `x`; a negative `x` throws.
    fn strict(x: f64) -> f64;
    /// `x`, and past 1 a string.
    fn label(x: f64) -> f64;
    /// `x` when it is positive; otherwise it ends without returning.
    fn partial(x: f64) -> f64;
    /// The entity whose bits are `x`.
    fn owner(x: f64) -> Entity;
    /// `n` levels through the Rust part, each `k` script calls deep.
    fn padded(n: f64, k: f64) -> f64;
    /// Throws a status of its own reason.
    fn refuses(x: f64) -> f64;
    /// Twice `host`.
    fn twice(host: f64) -> f64;
}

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

/// The script part's `strict` of `x`.
pub fn guarded(host: Host, x: f64) -> Result<f64, i32> {
    ts::strict(host, x)
}

/// The script part's `label` of `x`.
pub fn labelled(host: Host, x: f64) -> Result<f64, i32> {
    ts::label(host, x)
}

/// The script part's `partial` of `x`.
pub fn ended(host: Host, x: f64) -> Result<f64, i32> {
    ts::partial(host, x)
}

/// The script part's `owner` of `x`, as a number.
pub fn owned(host: Host, x: f64) -> Result<f64, i32> {
    ts::owner(host, x).map(|e| e as f64)
}

/// The script part's `deep` of `n`, which calls this again.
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

/// The script part's `padded` of `n` levels of `k` script calls.
pub fn bounce_pad(host: Host, n: f64, k: f64) -> Result<f64, i32> {
    ts::padded(host, n, k)
}

/// Calls the script part's `refuses`, handles its failure, reads the Registry, and refuses
/// `x` for a reason of its own when it is negative.
pub fn retried(host: Host, x: f64) -> Result<f64, i32> {
    let _ = ts::refuses(host, x);
    let _ = host.find_singleton("t.edges.none");
    if x < 0.0 {
        return Err(status::INVALID);
    }
    Ok(x)
}

/// One more than `x`; only natively.
#[cfg(not(target_arch = "wasm32"))]
pub fn native_only(x: f64) -> f64 {
    x + 1.0
}

/// One less than `x`; only on the web.
#[cfg(target_arch = "wasm32")]
pub fn web_only(x: f64) -> f64 {
    x - 1.0
}
