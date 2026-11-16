//! The CPU levels native module libraries are built for, and whether this CPU runs one.

use std::cell::RefCell;

thread_local! {
    /// The level this thread's checks take the CPU for, instead of the one detected.
    static TAKEN: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Whether this CPU runs code built for CPU level `level`: `baseline` always, `x86-64-v3` on an
/// x86-64 CPU with AVX2, FMA, BMI1, BMI2, LZCNT and MOVBE.
pub fn runs(level: &str) -> bool {
    if level != "x86-64-v3" {
        return true;
    }
    if let Some(taken) = TAKEN.with_borrow(Clone::clone) {
        return taken == level;
    }
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::is_x86_feature_detected as has;
        has!("avx2")
            && has!("fma")
            && has!("bmi1")
            && has!("bmi2")
            && has!("lzcnt")
            && has!("movbe")
    }
    #[cfg(not(target_arch = "x86_64"))]
    false
}

/// Runs `f` with this thread's checks taking the CPU for one of level `level` (`baseline` or
/// `x86-64-v3`), whatever it is.
pub fn with_level<R>(level: &str, f: impl FnOnce() -> R) -> R {
    let old = TAKEN.replace(Some(level.to_string()));
    let r = f();
    TAKEN.set(old);
    r
}
