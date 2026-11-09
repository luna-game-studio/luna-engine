//! TypeScript to JavaScript with oxc (parse, semantic, transform, codegen) to ES2022 with a
//! source map, and the import specifiers of every file from its module record.

use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::ast::{AssignmentExpression, AssignmentOperator, BinaryExpression, BinaryOperator};
use oxc_ast_visit::{Visit, walk};
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_diagnostics::OxcDiagnostic;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_sourcemap::SourceMap;
use oxc_span::SourceType;
use oxc_transformer::{TransformOptions, Transformer};

/// A file of a script module as the JS engine runs it.
pub struct Transformed {
    /// The JavaScript: ES2022 for a `.ts` file, the text itself for a `.js` file whose view
    /// accessors were not inlined.
    pub code: String,
    /// The specifiers it imports at run time, in source order; `import type` is left out.
    pub imports: Vec<String>,
    /// Positions in `code` back to the source; `None` for JavaScript that runs as written.
    pub(crate) map: Option<SourceMap<'static>>,
    /// Line and column of the first `**` or `**=` in the source, which a `platform` module may
    /// not use: engines round it differently and it is no `Math` function to replace.
    pub(crate) power: Option<(usize, usize)>,
}

/// Finds the first `**` or `**=`.
#[derive(Default)]
struct Power(Option<u32>);

impl<'a> Visit<'a> for Power {
    fn visit_binary_expression(&mut self, it: &BinaryExpression<'a>) {
        if it.operator == BinaryOperator::Exponential {
            self.0.get_or_insert(it.span.start);
        }
        walk::walk_binary_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if it.operator == AssignmentOperator::Exponential {
            self.0.get_or_insert(it.span.start);
        }
        walk::walk_assignment_expression(self, it);
    }
}

/// Line and column (both from 1) of byte `offset` in `text`.
fn line_col(text: &str, offset: u32) -> (usize, usize) {
    let before = &text[..(offset as usize).min(text.len())];
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (line, before[start..].chars().count() + 1)
}

/// The first error as the JS engine words a syntax error: `SyntaxError: <why>` and its position.
fn first_error<'a>(
    path: &str,
    text: &str,
    mut errors: impl Iterator<Item = &'a OxcDiagnostic>,
) -> Result<(), String> {
    let Some(e) = errors.next() else {
        return Ok(());
    };
    let at = e.labels.first().map_or(0, |l| l.offset());
    let (line, col) = line_col(text, at);
    Err(format!(
        "SyntaxError: {}\n    at {path}:{line}:{col}",
        e.message
    ))
}

/// Transforms the file at `path` (relative to its module's directory): a `.ts` file to
/// ES2022 JavaScript with a source map, a `.js` file as written; in both, view accessor calls
/// whose layout the file declares become typed-array indexing (a `.js` file then gets a source
/// map too). A syntax error is `Err` with its position in the file.
pub fn transform(path: &str, text: &str) -> Result<Transformed, String> {
    let ts = path.ends_with(".ts");
    let source_type = if ts {
        SourceType::ts()
    } else {
        SourceType::mjs()
    }
    .with_module(true);
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    first_error(path, text, parsed.diagnostics.errors())?;
    let requested = parsed.module_record.requested_modules.iter();
    let mut imports: Vec<(u32, String)> = requested
        .filter_map(|(name, uses)| {
            let first = uses.iter().find(|u| !u.is_type)?;
            Some((first.span.start, name.to_string()))
        })
        .collect();
    imports.sort();
    let imports = imports.into_iter().map(|(_, n)| n).collect();
    let mut power = Power::default();
    power.visit_program(&parsed.program);
    let power = power.0.map(|at| line_col(text, at));
    let as_written = |imports| Transformed {
        code: text.to_string(),
        imports,
        map: None,
        power,
    };
    let mut program = parsed.program;
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(ts)
        .with_enum_eval(ts)
        .build(&program);
    let scoping = if ts {
        first_error(path, text, semantic.diagnostics.errors())?;
        let options = TransformOptions::from_target("es2022").expect("es2022 is a target");
        let done = Transformer::new(&allocator, Path::new(path), &options)
            .build_with_scoping(semantic.semantic.into_scoping(), &mut program);
        first_error(path, text, done.diagnostics.errors())?;
        done.scoping
    } else if semantic.diagnostics.is_empty() {
        semantic.semantic.into_scoping()
    } else {
        // The engine reports the error where the file has it.
        return Ok(as_written(imports));
    };
    // JavaScript runs as written unless accessor calls were inlined.
    if !crate::inline::views(&allocator, &mut program, &scoping, text) && !ts {
        return Ok(as_written(imports));
    }
    let out = Codegen::new()
        .with_options(CodegenOptions {
            source_map_path: Some(PathBuf::from(path)),
            ..CodegenOptions::default()
        })
        .build(&program);
    Ok(Transformed {
        code: out.code,
        imports,
        map: out.map.map(SourceMap::into_owned),
        power,
    })
}

/// `text` with every `<path>:<line>:<col>` of the JavaScript of `path` replaced by the position
/// in the TypeScript that `map` gives.
pub(crate) fn remap(text: &str, path: &str, map: &SourceMap) -> String {
    let table = map.generate_lookup_table();
    remap_with(text, path, |line, col| {
        let token = map.lookup_token_approx(&table, line.checked_sub(1)?, col.saturating_sub(1))?;
        Some((token.get_src_line() + 1, token.get_src_col() + 1))
    })
}

/// `text` with every `<path>:<line>:<col>` replaced by the position `to` gives for it (both
/// from 1); positions `to` has none for stay.
pub(crate) fn remap_with(
    text: &str,
    path: &str,
    to: impl Fn(u32, u32) -> Option<(u32, u32)>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let pattern = format!("{path}:");
    while let Some(at) = rest.find(&pattern) {
        let path_char = |c: char| c.is_alphanumeric() || "/._-".contains(c);
        let whole = rest[..at].chars().next_back().is_none_or(|c| !path_char(c));
        let after = &rest[at + pattern.len()..];
        let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let (n, tail) = after.split_at(digits(after));
        let pos = tail.strip_prefix(':').and_then(|t| {
            let (c, tail) = t.split_at(digits(t));
            let (l, c) = to(n.parse::<u32>().ok()?, c.parse::<u32>().ok()?)?;
            Some((format!("{pattern}{l}:{c}"), tail))
        });
        match pos {
            Some((mapped, tail)) if whole => {
                out.push_str(&rest[..at]);
                out.push_str(&mapped);
                rest = tail;
            }
            _ => {
                out.push_str(&rest[..at + pattern.len()]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}
