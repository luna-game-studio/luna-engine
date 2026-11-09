//! Replicas: more contexts of a script module, one per pool thread, that run its parallel
//! systems' chunks. A replica evaluates the module's program and runs its `load` in replay:
//! every registration returns what the module's own load got for the same call, in the same
//! order, and registers nothing; a registration that differs faults the module.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;

use crate::raw::{Arg, RAW, Raw, Ret};

/// A registration of a module's load, as its replicas replay it.
pub(crate) struct Logged {
    raw: Raw,
    args: Vec<String>,
    pub(crate) ret: Ret,
    /// Why it failed, if it did.
    pub(crate) error: Option<String>,
}

impl Logged {
    /// Whether `raw` registers something (or returns an id a registration made), so a replica
    /// replays it instead of running it.
    pub(crate) fn registers(raw: Raw) -> bool {
        matches!(
            raw,
            Raw::RegisterComponent
                | Raw::RegisterChannel
                | Raw::BlobId
                | Raw::Singleton
                | Raw::SymbolIntern
                | Raw::RegisterSystem
                | Raw::RegisterCapability
                | Raw::ProvideApi
                | Raw::UseApi
        )
    }

    pub(crate) fn new(raw: Raw, args: &[Arg], ret: Ret, error: Option<String>) -> Logged {
        let args = args.iter().map(|a| match a {
            Arg::Num(n) => n.to_string(),
            Arg::Text(t) => t.clone(),
            Arg::Bytes(b) => format!("{} bytes", b.len()),
            Arg::Ids(ids) => format!("{ids:?}"),
        });
        Logged {
            raw,
            args: args.collect(),
            ret,
            error,
        }
    }

    pub(crate) fn same_call(&self, other: &Logged) -> bool {
        self.raw == other.raw && self.args == other.args
    }
}

impl fmt::Display for Logged {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let name = RAW
            .iter()
            .find(|r| r.raw == self.raw)
            .map_or("?", |r| r.name);
        write!(f, "`{name}({})`", self.args.join(", "))
    }
}

/// Live replicas by module name, for `testing::replicas`.
static LIVE: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

/// Counts a replica of a module while it lives.
pub(crate) struct Live(String);

impl Live {
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn new(module: &str) -> Live {
        *LIVE.lock().unwrap().entry(module.to_string()).or_default() += 1;
        Live(module.to_string())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(n) = LIVE.lock().unwrap().get_mut(&self.0) {
            *n -= 1;
        }
    }
}

/// How many replicas of script modules named `module` are alive in this process.
pub(crate) fn live(module: &str) -> usize {
    LIVE.lock().unwrap().get(module).copied().unwrap_or(0)
}
