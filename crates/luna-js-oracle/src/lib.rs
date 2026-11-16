//! Official QuickJS at the pinned commit, as the oracle of `luna-js`'s differential tests:
//! [`run`] runs a program on it, with its local time in UTC, and returns what the program
//! printed and how it ended.
//!
//! The build script compiles QuickJS from the source cache `tools/fetch-js-sources.sh`
//! fills. Its licence is in `LICENSE-QUICKJS`.

mod sources;

pub use sources::sources_in;

/// The commit of official QuickJS this crate was built from; empty when it was built
/// without one.
pub const COMMIT: &str = env!("LUNA_JS_ORACLE_COMMIT");

/// How a program ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// It ran to its end.
    Normal,
    /// It threw what nothing caught.
    Threw {
        /// The name of the constructor of what was thrown: `constructor.name` read from
        /// an object, and empty when that is not a string or a primitive was thrown.
        constructor: String,
    },
    /// It is not a program: no part of it ran.
    SyntaxError,
}

/// What a program did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// What `print` wrote: a line per call, the arguments as strings with a space between
    /// them. Printable ASCII is written as itself; every other UTF-16 code unit, and the
    /// backslash, as `\uXXXX`.
    pub printed: String,
    /// How it ended.
    pub ended: Ended,
    /// When QuickJS met one of its limits (its memory, its stack, the length of a string),
    /// caught or not: how many lines were printed before the first.
    pub limit: Option<usize>,
    /// How many of the jobs after the program threw.
    pub job_errors: usize,
}

/// Runs `source` as a script of a new realm of official QuickJS whose global object has
/// `print` and `gc`, which runs the cycle collector. Fails when this crate was built
/// without QuickJS's sources, naming the script that fetches them, and when the program
/// did not end.
pub fn run(source: &str) -> Result<Outcome, String> {
    quickjs::run(source)
}

#[cfg(not(quickjs))]
mod quickjs {
    use std::path::PathBuf;

    use super::*;

    pub fn run(_: &str) -> Result<Outcome, String> {
        let named = std::env::var_os("LUNA_JS_SOURCES").map(PathBuf::from);
        Err(match sources_in(named) {
            Err(missing) => missing,
            Ok(_) => "this crate was built without official QuickJS".to_string(),
        })
    }
}

#[cfg(quickjs)]
mod quickjs {
    use std::ffi::{CString, c_char, c_int};

    use super::*;

    /// A buffer the C side allocated.
    #[repr(C)]
    struct Text {
        bytes: *mut u8,
        len: usize,
        capacity: usize,
    }

    impl Text {
        /// The text of the buffer, which the C side wrote as ASCII.
        fn text(&self) -> String {
            if self.bytes.is_null() {
                return String::new();
            }
            // SAFETY: the C side wrote `len` bytes at `bytes` and frees them only in
            // `luna_oracle_free`, which runs after this copy.
            let bytes = unsafe { std::slice::from_raw_parts(self.bytes, self.len) };
            String::from_utf8_lossy(bytes).into_owned()
        }
    }

    /// What `luna_oracle_run` fills in.
    #[repr(C)]
    struct Raw {
        ended: c_int,
        printed: Text,
        constructor: Text,
        limited: c_int,
        limit_lines: usize,
        job_errors: usize,
    }

    unsafe extern "C" {
        fn luna_oracle_run(source: *const c_char, len: usize, outcome: *mut Raw);
        fn luna_oracle_free(outcome: *mut Raw);
        fn tzset();
    }

    /// Puts official QuickJS's local time in UTC, as `luna-js`'s test hosts have it: its
    /// `Date` reads the C library's time zone, which `TZ` names.
    fn utc() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            // SAFETY: `set_var` and `tzset` need that no other thread of the process reads
            // or writes the environment while they run, for the whole process. Rust's
            // readers and writers take the lock `set_var` takes; the only C code in a process
            // that links this crate that reads the environment is QuickJS's `Date` and the C
            // library's `tzset`, and every run of QuickJS calls this first and waits on the
            // `Once` until it is done.
            unsafe {
                std::env::set_var("TZ", "UTC");
                tzset();
            }
        });
    }

    pub fn run(source: &str) -> Result<Outcome, String> {
        utc();
        let text = CString::new(source).map_err(|_| "the program has a zero byte")?;
        let mut raw = std::mem::MaybeUninit::<Raw>::uninit();
        // SAFETY: `text` is `source` with the zero byte QuickJS reads after it, and
        // `luna_oracle_run` writes every field of `raw` before it returns.
        let raw = unsafe {
            luna_oracle_run(text.as_ptr(), source.len(), raw.as_mut_ptr());
            raw.assume_init_mut()
        };
        let printed = raw.printed.text();
        let (limit, job_errors) = (
            (raw.limited != 0).then_some(raw.limit_lines),
            raw.job_errors,
        );
        let ended = match raw.ended {
            0 => Ok(Ended::Normal),
            1 => Ok(Ended::Threw {
                constructor: raw.constructor.text(),
            }),
            2 => Ok(Ended::SyntaxError),
            _ => Err("the program did not end on official QuickJS".to_string()),
        };
        // SAFETY: `raw` is what `luna_oracle_run` filled in, freed once.
        unsafe { luna_oracle_free(raw) };
        Ok(Outcome {
            printed,
            ended: ended?,
            limit,
            job_errors,
        })
    }
}
