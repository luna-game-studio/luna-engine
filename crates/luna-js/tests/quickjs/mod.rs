//! Official QuickJS as the oracle of the comparisons.

use luna_js::testing::oracle::{Ended, Outcome, difference, program, run};

/// What `program` does on official QuickJS.
pub fn quickjs(program: &str) -> Outcome {
    let ran = luna_js_oracle::run(program).unwrap_or_else(|failed| panic!("{failed}"));
    let ended = match ran.ended {
        luna_js_oracle::Ended::Normal => Ended::Normal,
        luna_js_oracle::Ended::Threw { constructor } => Ended::Threw { constructor },
        luna_js_oracle::Ended::SyntaxError => Ended::SyntaxError,
    };
    let printed = ran.printed;
    Outcome { printed, ended }
}

/// What differs between `luna-js` and official QuickJS in what `source`, called `name`,
/// does after the printer.
pub fn compare(name: &str, source: &str) -> Option<String> {
    let program = program(source);
    match run(&program) {
        Ok(luna) => difference(name, &luna, &quickjs(&program)),
        Err(failed) => Some(format!("{name}: {failed}")),
    }
}
