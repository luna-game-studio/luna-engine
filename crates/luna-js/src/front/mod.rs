//! The front end: oxc parses a source and checks its early errors, and this module adds what
//! the compiler needs to know before it emits code: that the source is not nested deeper
//! than the compiler and the parser recurse safely, and which bindings a closure captures.

#![forbid(unsafe_code)]

mod annex_b;
mod depth;
mod nesting;

use oxc_allocator::Allocator;
use std::collections::HashSet;

use oxc_ast::ast::{
    ArrowFunctionExpression, Function, IdentifierReference, Program, PropertyDefinition,
    StaticBlock,
};
use oxc_ast_visit::{Visit, walk};
use oxc_diagnostics::OxcDiagnostic;
use oxc_parser::{ParseOptions, Parser};
use oxc_semantic::{
    ReferenceId, ScopeFlags, ScopeId, Scoping, Semantic, SemanticBuilder, SymbolId,
};
use oxc_span::SourceType;

use crate::limits::Terminated;
pub(crate) use annex_b::{BlockFunctions, block_functions};

pub use depth::{FUNCTION_UNITS, MAX_DEPTH};
pub use nesting::MAX_NESTING;

/// What a source is parsed as.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal {
    /// A script.
    Script,
    /// A module: strict, with `import` and `export`.
    Module,
}

/// Why a source is not a program: what a `SyntaxError` says; or why compiling it stopped
/// before the end.
#[derive(Debug)]
pub struct SyntaxError {
    /// What is wrong.
    pub message: String,
    /// The offset in the source where it is.
    pub offset: u32,
    /// Whether the source may well be a program, in syntax the engine does not compile
    /// yet: not an error of the source.
    pub unsupported: bool,
    /// The limit that stopped the compile, which is no error of the source.
    pub stopped: Option<Terminated>,
}

impl SyntaxError {
    pub(crate) fn new(message: impl Into<String>, offset: u32) -> SyntaxError {
        let (message, unsupported, stopped) = (message.into(), false, None);
        SyntaxError {
            message,
            offset,
            unsupported,
            stopped,
        }
    }

    /// The compile stopped at `offset` by the limit `why`.
    pub(crate) fn stopped(why: Terminated, offset: u32) -> SyntaxError {
        SyntaxError {
            stopped: Some(why),
            ..SyntaxError::new("the compile stopped at a limit", offset)
        }
    }

    /// What is refused because the engine does not compile `what` yet.
    pub(crate) fn unsupported(what: &str, offset: u32) -> SyntaxError {
        SyntaxError {
            unsupported: true,
            ..SyntaxError::new(format!("{what} not supported yet"), offset)
        }
    }

    fn from_oxc(diagnostic: &OxcDiagnostic) -> SyntaxError {
        let offset = diagnostic.labels.first().map_or(0, |label| label.offset());
        SyntaxError::new(diagnostic.message.to_string(), offset)
    }
}

/// Parses `text` and checks its early errors. The program lives in `allocator`.
pub(crate) fn parse<'a>(
    allocator: &'a Allocator,
    text: &'a str,
    goal: Goal,
) -> Result<Program<'a>, SyntaxError> {
    nesting::check(text, goal)?;
    let source_type = match goal {
        Goal::Script => SourceType::script(),
        Goal::Module => SourceType::mjs(),
    };
    let options = ParseOptions {
        // Regular expressions are checked by the compiler, with the engine's own parser.
        parse_regular_expression: false,
        // No node for parentheses: an optional chain's own node says where it ends.
        preserve_parens: false,
        ..ParseOptions::default()
    };
    let parsed = Parser::new(allocator, text, source_type)
        .with_options(options)
        .parse();
    match parsed.diagnostics.errors().next() {
        Some(error) => Err(SyntaxError::from_oxc(error)),
        None if parsed.fatal_error => Err(SyntaxError::new("the source is not a program", 0)),
        None => {
            depth::check(&parsed.program)?;
            Ok(parsed.program)
        }
    }
}

/// The scopes, symbols and references of `program`, with the early errors the parser
/// leaves to this pass.
pub(crate) fn analyze<'a>(program: &'a Program<'a>) -> Result<Semantic<'a>, SyntaxError> {
    let built = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(program);
    match built.diagnostics.errors().next() {
        Some(error) => Err(SyntaxError::from_oxc(error)),
        None => Ok(built.semantic),
    }
}

/// The scope of the function `scope` is in: the nearest one that is a function's, an
/// arrow's or the program's.
pub(crate) fn function_scope(scoping: &Scoping, scope: ScopeId) -> ScopeId {
    let is_function = |scope: &ScopeId| {
        let flags = scoping.scope_flags(*scope);
        flags.intersects(ScopeFlags::Function | ScopeFlags::Top | ScopeFlags::ClassStaticBlock)
    };
    let found = scoping.scope_ancestors(scope).find(is_function);
    found.unwrap_or_else(|| scoping.root_scope_id())
}

/// For each symbol, whether a function other than the one that declares it refers to it:
/// such a binding lives in a variable reference, the others in registers. A class field's
/// initializer is a function of its own, though the analysis puts it in the class's scope.
pub(crate) fn captured(scoping: &Scoping, program: &Program) -> Vec<bool> {
    let mut fields = Initializers {
        inside: false,
        references: HashSet::new(),
    };
    fields.visit_program(program);
    let is_captured = |symbol: SymbolId| {
        let home = function_scope(scoping, scoping.symbol_scope_id(symbol));
        let mut references = scoping.get_resolved_reference_ids(symbol).iter();
        references.any(|id| {
            let reference = scoping.get_reference(*id);
            function_scope(scoping, reference.scope_id()) != home || fields.references.contains(id)
        })
    };
    scoping.symbol_ids().map(is_captured).collect()
}

/// The references in class field initializers that no function inside them makes.
struct Initializers {
    inside: bool,
    references: HashSet<ReferenceId>,
}

impl Initializers {
    fn within(&mut self, inside: bool, walk: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.inside, inside);
        walk(self);
        self.inside = outer;
    }
}

impl<'a> Visit<'a> for Initializers {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if self.inside
            && let Some(id) = it.reference_id.get()
        {
            self.references.insert(id);
        }
    }

    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
        self.visit_property_key(&it.key);
        if let Some(value) = &it.value {
            self.within(true, |v| v.visit_expression(value));
        }
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        self.within(false, |v| walk::walk_function(v, it, flags));
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.within(false, |v| walk::walk_arrow_function_expression(v, it));
    }

    fn visit_static_block(&mut self, it: &StaticBlock<'a>) {
        self.within(false, |v| walk::walk_static_block(v, it));
    }
}
