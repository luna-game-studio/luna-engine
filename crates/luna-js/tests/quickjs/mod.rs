//! Official QuickJS as the oracle of the comparisons.

use luna_js::testing::oracle::{Ended, Outcome};

/// What `program` does on official QuickJS.
pub fn quickjs(program: &str) -> Result<Outcome, String> {
    let ran = luna_js_oracle::run(program)?;
    let ended = match ran.ended {
        luna_js_oracle::Ended::Normal => Ended::Normal,
        luna_js_oracle::Ended::Threw { constructor } => Ended::Threw { constructor },
        luna_js_oracle::Ended::SyntaxError => Ended::SyntaxError,
    };
    let (printed, limit, job_errors) = (ran.printed, ran.limit, ran.job_errors);
    Ok(Outcome {
        printed,
        ended,
        limit,
        job_errors,
    })
}
