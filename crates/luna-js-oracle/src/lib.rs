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
    quickjs::run(source, false)
}

/// [`run`] without a bound on the program's time, with `__now` in its realm: for a benchmark
/// that ends by itself.
pub fn run_unstopped(source: &str) -> Result<Outcome, String> {
    quickjs::run(source, true)
}

/// What a timed run measured: each frame's milliseconds, and the outcome.
#[derive(Debug, Clone)]
pub struct Timed {
    pub frames: Vec<f64>,
    pub outcome: Outcome,
}

/// The program a timed run runs: `source`, which defines `frame()`, then 10 frames to warm
/// up and `frames` frames each timed with the realm's `__now()`, a monotonic clock in
/// milliseconds; the times are printed on the last line. The same text times a program on
/// another engine whose realm has `__now`.
pub fn timed_program(source: &str, frames: usize) -> String {
    format!(
        "{source}\n;(function () {{\n\
         for (let k = 0; k < 10; k++) frame();\n\
         const times = [];\n\
         for (let k = 0; k < {frames}; k++) {{ const t = __now(); frame(); times.push(__now() - t); }}\n\
         print(times.join(' '));\n}})();\n"
    )
}

/// Runs [`timed_program`] of `source` on official QuickJS, whose realm has `print`, `gc` and
/// `__now`: the frames' times, and what else it printed before them.
pub fn run_timed(source: &str, frames: usize) -> Result<Timed, String> {
    let mut outcome = quickjs::run(&timed_program(source, frames), true)?;
    if outcome.ended != Ended::Normal {
        return Err(format!(
            "the timed run ended {:?}: {}",
            outcome.ended, outcome.printed
        ));
    }
    let printed = outcome.printed.trim_end().to_string();
    let (before, last) = printed.rsplit_once('\n').unwrap_or(("", &printed));
    let frames = last
        .split(' ')
        .map(|time| time.parse().map_err(|_| format!("not a time: {time}")))
        .collect::<Result<_, _>>()?;
    outcome.printed = before.to_string();
    Ok(Timed { frames, outcome })
}

/// What official QuickJS made of a source it compiled without running it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compiled {
    /// It compiled.
    Compiled,
    /// It is not a program: a SyntaxError.
    SyntaxError,
    /// QuickJS met one of its own limits (its stack, its memory) before it knew.
    Limit,
}

/// Compiles `source`, WTF-8 text, as a script or as a module of a new realm of official
/// QuickJS, without running it. Fails when this crate was built without QuickJS's sources.
pub fn compile(source: &[u8], module: bool) -> Result<Compiled, String> {
    quickjs::compile(source, module)
}

/// Compiles each of `sources`, WTF-8 text that a zero byte ends, as a script or as a
/// module without running it, one after another in one new realm of official QuickJS: how
/// many compiled. Fails when this crate was built without QuickJS's sources.
pub fn compile_all(sources: &[(&[u8], bool)]) -> Result<usize, String> {
    assert!(sources.iter().all(|(text, _)| text.last() == Some(&0)));
    quickjs::compile_all(sources)
}

#[cfg(not(quickjs))]
mod quickjs {
    use std::path::PathBuf;

    use super::*;

    pub fn compile(_: &[u8], _: bool) -> Result<Compiled, String> {
        run("", false).map(|_| Compiled::Compiled)
    }

    pub fn compile_all(_: &[(&[u8], bool)]) -> Result<usize, String> {
        run("", false).map(|_| 0)
    }

    pub fn run(_: &str, _: bool) -> Result<Outcome, String> {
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
        fn luna_oracle_compile(source: *const c_char, len: usize, module: c_int) -> c_int;
        fn luna_oracle_compile_all(
            sources: *const *const c_char,
            lens: *const usize,
            modules: *const c_int,
            count: usize,
        ) -> usize;
        fn luna_oracle_run(source: *const c_char, len: usize, timed: c_int, outcome: *mut Raw);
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

    pub fn compile_all(sources: &[(&[u8], bool)]) -> Result<usize, String> {
        let texts: Vec<*const c_char> = sources
            .iter()
            .map(|(text, _)| text.as_ptr().cast())
            .collect();
        let lens: Vec<usize> = sources.iter().map(|(text, _)| text.len() - 1).collect();
        let modules: Vec<c_int> = sources
            .iter()
            .map(|(_, module)| c_int::from(*module))
            .collect();
        // SAFETY: each text is followed by the zero byte QuickJS reads after it, and the
        // three lists are as long as `sources`.
        Ok(unsafe {
            luna_oracle_compile_all(
                texts.as_ptr(),
                lens.as_ptr(),
                modules.as_ptr(),
                sources.len(),
            )
        })
    }

    pub fn compile(source: &[u8], module: bool) -> Result<Compiled, String> {
        // QuickJS reads a zero byte after the text, which may hold zero bytes of its own.
        let mut text = source.to_vec();
        text.push(0);
        // SAFETY: `text` is `source` with the zero byte QuickJS reads after it.
        let ended =
            unsafe { luna_oracle_compile(text.as_ptr().cast(), source.len(), c_int::from(module)) };
        Ok(match ended {
            0 => Compiled::Compiled,
            1 => Compiled::SyntaxError,
            _ => Compiled::Limit,
        })
    }

    pub fn run(source: &str, timed: bool) -> Result<Outcome, String> {
        utc();
        let text = CString::new(source).map_err(|_| "the program has a zero byte")?;
        let mut raw = std::mem::MaybeUninit::<Raw>::uninit();
        // SAFETY: `text` is `source` with the zero byte QuickJS reads after it, and
        // `luna_oracle_run` writes every field of `raw` before it returns.
        let raw = unsafe {
            luna_oracle_run(
                text.as_ptr(),
                source.len(),
                c_int::from(timed),
                raw.as_mut_ptr(),
            );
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
