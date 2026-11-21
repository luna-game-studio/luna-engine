//! The build report: every function of a module with its form, and for each one that runs
//! interpreted, its reason and a detail.

use serde_json::{Value, json};

/// How a function runs in the compiled form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Compiled,
    Interpreted,
}

/// Why a function runs interpreted: a closed list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// It uses a construct that does not compile yet, or is registration code.
    Construct,
    /// It uses `any`, `as`, `!` or an index luna cannot prove.
    Unsound,
    /// Its callers pass different types.
    Polymorphic,
    /// It uses the result of a function that runs interpreted.
    UntypedResult,
    /// It captures a binding of a type that does not compile.
    Capture,
    /// A parallel system writes a module cell.
    ParallelCell,
}

impl Reason {
    pub fn name(self) -> &'static str {
        match self {
            Reason::Construct => "construct",
            Reason::Unsound => "unsound",
            Reason::Polymorphic => "polymorphic",
            Reason::UntypedResult => "untyped_result",
            Reason::Capture => "capture",
            Reason::ParallelCell => "parallel_cell",
        }
    }
}

/// One function of the report.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    /// `file:line:column` of its start.
    pub at: String,
    pub form: Form,
    pub reason: Option<Reason>,
    /// What the reason is about, empty for a compiled function.
    pub detail: String,
}

/// The build report of a module.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub module: String,
    /// The library's build id.
    pub build: String,
    pub functions: Vec<Entry>,
}

impl Report {
    /// `report.json`: the module, its build, the counts and every function.
    pub fn json(&self) -> Value {
        let count = |f: Form| self.functions.iter().filter(|e| e.form == f).count();
        let functions: Vec<Value> = self
            .functions
            .iter()
            .map(|e| {
                let form = match e.form {
                    Form::Compiled => "compiled",
                    Form::Interpreted => "interpreted",
                };
                let mut v = json!({ "key": e.key, "at": e.at, "form": form });
                if let Some(r) = e.reason {
                    v["reason"] = json!(r.name());
                    v["detail"] = json!(e.detail);
                }
                v
            })
            .collect();
        json!({
            "module": self.module,
            "build": self.build,
            "compiled": count(Form::Compiled),
            "interpreted": count(Form::Interpreted),
            "functions": functions,
        })
    }
}
