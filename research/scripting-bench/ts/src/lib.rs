//! TypeScript to JavaScript for script modules, by two Rust crates: oxc (parse, semantic,
//! transform, print) and swc's fast type stripper (`swc_ts_fast_strip`, the stripper Node.js
//! uses), in its strip-only mode (types replaced by spaces, so every line and column of the
//! output is the source's) and in its transform mode. A library so the browser harness can time
//! and size them inside the engine's wasm module.

/// The strippers compiled in, by name.
pub fn strippers() -> Vec<(&'static str, fn(&str) -> Result<String, String>)> {
    #[allow(unused_mut)]
    let mut v: Vec<(&'static str, fn(&str) -> Result<String, String>)> = Vec::new();
    #[cfg(feature = "oxc")]
    v.push(("ts-oxc", oxc));
    #[cfg(feature = "swc")]
    {
        v.push(("ts-swc-strip", swc_strip));
        v.push(("ts-swc-transform", swc_transform));
    }
    v
}

#[cfg(feature = "oxc")]
pub fn oxc(src: &str) -> Result<String, String> {
    use oxc_allocator::Allocator;
    use oxc_codegen::Codegen;
    use oxc_parser::Parser;
    use oxc_semantic::SemanticBuilder;
    use oxc_span::SourceType;
    use oxc_transformer::{TransformOptions, Transformer};

    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, src, SourceType::ts()).parse();
    if let Some(e) = ret.diagnostics.first() {
        return Err(format!("{e:?}"));
    }
    let mut program = ret.program;
    let scoping = SemanticBuilder::new()
        .build(&program)
        .semantic
        .into_scoping();
    let ret = Transformer::new(
        &allocator,
        std::path::Path::new("script.ts"),
        &TransformOptions::default(),
    )
    .build_with_scoping(scoping, &mut program);
    if let Some(e) = ret.diagnostics.first() {
        return Err(format!("{e:?}"));
    }
    Ok(Codegen::new().build(&program).code)
}

#[cfg(feature = "swc")]
fn swc(src: &str, mode: swc_ts_fast_strip::Mode) -> Result<String, String> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use swc_common::errors::{DiagnosticBuilder, Emitter, HANDLER, Handler};
    use swc_common::sync::Lrc;
    use swc_common::{GLOBALS, SourceMap};

    struct Count(Arc<AtomicUsize>);
    impl Emitter for Count {
        fn emit(&mut self, _db: &mut DiagnosticBuilder<'_>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    GLOBALS.set(&Default::default(), || {
        let cm: Lrc<SourceMap> = Default::default();
        let errors = Arc::new(AtomicUsize::new(0));
        let handler = Handler::with_emitter(true, false, Box::new(Count(errors.clone())));
        let options = swc_ts_fast_strip::Options {
            mode,
            ..Default::default()
        };
        let out = HANDLER.set(&handler, || {
            swc_ts_fast_strip::operate(&cm, &handler, src.to_string(), options)
        });
        if handler.has_errors() {
            return Err(format!("{} diagnostics", errors.load(Ordering::Relaxed)));
        }
        out.map(|o| o.code).map_err(|e| e.to_string())
    })
}

#[cfg(feature = "swc")]
pub fn swc_strip(src: &str) -> Result<String, String> {
    swc(src, swc_ts_fast_strip::Mode::StripOnly)
}

#[cfg(feature = "swc")]
pub fn swc_transform(src: &str) -> Result<String, String> {
    swc(src, swc_ts_fast_strip::Mode::Transform)
}

/// Times `f` on `src` `reps` times with `now` (ms) and returns the samples, or the error.
pub fn time(
    f: fn(&str) -> Result<String, String>,
    src: &str,
    reps: usize,
    now: fn() -> f64,
) -> Result<(Vec<f64>, String), String> {
    let mut samples = Vec::with_capacity(reps);
    let mut out = String::new();
    for _ in 0..reps {
        let t = now();
        out = f(src)?;
        samples.push(now() - t);
    }
    Ok((samples, out))
}

/// A record line in the bench's JSON format.
pub fn record(runtime: &str, samples: &[f64], ok: bool, note: &str) -> String {
    let s: Vec<String> = samples.iter().map(|v| format!("{v}")).collect();
    format!(
        "{{\"runtime\":\"{runtime}\",\"bench\":\"ts_strip\",\"unit\":\"ms\",\"samples\":[{}],\"ok\":{ok},\"note\":\"{}\"}}",
        s.join(","),
        note.replace('\\', "\\\\").replace('"', "'")
    )
}

/// Checks that the output kept the code and lost the types.
pub fn check(out: &str) -> Result<(), String> {
    for gone in [
        "interface ",
        "import type",
        ": number",
        "as const",
        "private ",
    ] {
        if out.contains(gone) {
            return Err(format!("output still contains `{gone}`"));
        }
    }
    for kept in ["function load()", "class Burst", "physics.raycast("] {
        if !out.contains(kept) {
            return Err(format!("output lost `{kept}`"));
        }
    }
    Ok(())
}
