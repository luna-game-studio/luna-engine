//! The front end: oxc parses a source and checks its early errors, and this module adds what
//! the compiler needs to know before it emits code: that the source is not nested deeper
//! than the compiler and the parser recurse safely, and which bindings a closure captures.

#![forbid(unsafe_code)]

mod annex_b;
mod depth;
mod nesting;

use oxc_allocator::Allocator;
use std::collections::{HashMap, HashSet};

use oxc_ast::ast::{
    ArrowFunctionExpression, CallExpression, Function, IdentifierReference, Program,
    PropertyDefinition, StaticBlock,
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

/// The native stack a parse and compile take besides their nesting.
const COMPILE_BASE_STACK: usize = 64 << 10;
/// The most native stack a parse and compile take a unit of nesting: [`MAX_NESTING`] units,
/// the deepest compile, take about 1.0 MiB on x86-64.
const COMPILE_UNIT_STACK: usize = 1 << 10;
/// The native stack the deepest parse and compile may take.
pub const DEEPEST_COMPILE_STACK: usize =
    COMPILE_BASE_STACK + COMPILE_UNIT_STACK * MAX_NESTING as usize;

/// The native stack parsing and compiling `text` may take, by how deep it nests, or why the
/// parse refuses it before it recurses (nested past [`MAX_NESTING`] units, say).
pub fn compile_stack(text: &str, goal: Goal) -> Result<usize, SyntaxError> {
    let deepest = nesting::deepest(text, goal)?;
    Ok(COMPILE_BASE_STACK + COMPILE_UNIT_STACK * deepest as usize)
}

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
    parse_in(allocator, text, goal, &Context::default())
}

/// What the code around an eval lets the eval's code use, which a script may not.
#[derive(Default)]
pub(crate) struct Context<'c> {
    /// `new.target`: the eval is called in a function.
    pub new_target: bool,
    /// `super.x`: the eval is called in a method.
    pub super_property: bool,
    /// `super()`: the eval is called in a derived class's constructor.
    pub super_call: bool,
    /// Whether a class around the call has the private name, given without its `#`.
    pub private: Option<&'c dyn Fn(&str) -> bool>,
}

impl Context<'_> {
    /// Whether `diagnostic` is no error in this context: what the code around lets the
    /// eval's code use, outside the functions in it that are not arrows, which `spans` are.
    fn allows(&self, diagnostic: &OxcDiagnostic, spans: &[(u32, u32)]) -> bool {
        let message = diagnostic.message.as_ref();
        let offset = diagnostic.labels.first();
        let offset = offset.map_or(0, |label| label.offset());
        let outside = || {
            !spans
                .iter()
                .any(|(start, end)| *start < offset && offset < *end)
        };
        match message {
            "Unexpected new.target expression" => self.new_target,
            "'super' can only be referenced in members of derived classes or object literal expressions." => {
                self.super_property && outside()
            }
            _ if message.starts_with("Super calls are not permitted") => {
                self.super_call && outside()
            }
            _ => {
                let undeclared = message
                    .strip_prefix("Private field '#")
                    .and_then(|rest| rest.strip_suffix("' must be declared in an enclosing class"));
                let outside = message
                    .strip_prefix("Private identifier '#")
                    .and_then(|rest| rest.strip_suffix("' is not allowed outside class bodies"));
                match (undeclared.or(outside), self.private) {
                    (Some(name), Some(has)) => has(name),
                    _ => false,
                }
            }
        }
    }
}

/// The spans of the functions in `program` that are not arrows.
fn function_spans(program: &Program) -> Vec<(u32, u32)> {
    struct Spans(Vec<(u32, u32)>);
    impl<'a> Visit<'a> for Spans {
        fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
            self.0.push((it.span.start, it.span.end));
            walk::walk_function(self, it, flags);
        }
    }
    let mut spans = Spans(Vec::new());
    spans.visit_program(program);
    spans.0
}

/// Parses `text` as [`parse`] does, in `context`.
pub(crate) fn parse_in<'a>(
    allocator: &'a Allocator,
    text: &'a str,
    goal: Goal,
    context: &Context,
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
    let spans = match parsed.diagnostics.errors().next() {
        Some(_) => function_spans(&parsed.program),
        None => Vec::new(),
    };
    let mut errors = parsed.diagnostics.errors();
    match errors.find(|error| parsed.fatal_error || !context.allows(error, &spans)) {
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
    analyze_in(program, &Context::default())
}

/// Analyzes `program` as [`analyze`] does, in `context`.
pub(crate) fn analyze_in<'a>(
    program: &'a Program<'a>,
    context: &Context,
) -> Result<Semantic<'a>, SyntaxError> {
    let built = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(program);
    let spans = match built.diagnostics.errors().next() {
        Some(_) => function_spans(program),
        None => Vec::new(),
    };
    match built
        .diagnostics
        .errors()
        .find(|error| !context.allows(error, &spans))
    {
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
        let scope = scoping.symbol_scope_id(symbol);
        // A direct eval in the scope, or in one inside it, may reach the binding.
        if scoping.scope_flags(scope).contains_direct_eval() {
            return true;
        }
        let home = function_scope(scoping, scope);
        let mut references = scoping.get_resolved_reference_ids(symbol).iter();
        references.any(|id| {
            let reference = scoping.get_reference(*id);
            function_scope(scoping, reference.scope_id()) != home || fields.references.contains(id)
        })
    };
    scoping.symbol_ids().map(is_captured).collect()
}

/// The scope of each call of `program` that may be a direct eval, by where the call starts.
pub(crate) fn eval_calls(program: &Program) -> HashMap<u32, ScopeId> {
    struct Calls {
        scopes: Vec<ScopeId>,
        calls: HashMap<u32, ScopeId>,
    }
    impl<'a> Visit<'a> for Calls {
        fn enter_scope(&mut self, _: ScopeFlags, scope: &std::cell::Cell<Option<ScopeId>>) {
            self.scopes
                .push(scope.get().expect("the analysis numbers each scope"));
        }

        fn leave_scope(&mut self) {
            self.scopes.pop();
        }

        fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
            if !it.optional && it.callee.is_specific_id("eval") {
                let scope = *self.scopes.last().expect("a call is in a scope");
                self.calls.insert(it.span.start, scope);
            }
            walk::walk_call_expression(self, it);
        }
    }
    let mut calls = Calls {
        scopes: Vec::new(),
        calls: HashMap::new(),
    };
    calls.visit_program(program);
    calls.calls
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

/// Source text made of UTF-16 code units, as the parser reads it: UTF-8, where each
/// surrogate without its other half is the escape `\uXXXX` of it, or `uXXXX` after an odd
/// run of backslashes, which then starts the escape. Inside a string literal or a cooked
/// template the escape is the code unit; elsewhere it is no more an error than the code unit
/// was, and the raw text of a template, a regular expression's body and a function's source
/// take the code unit back where each escape starts (`lone`).
#[derive(Default)]
pub(crate) struct Text {
    pub text: String,
    /// Where each escape of a lone surrogate starts in `text`, in order.
    pub lone: Vec<u32>,
    /// How many code units the text was made of.
    pub units: u64,
}

impl Text {
    /// An empty text with room for `bytes` and for `lone` escapes.
    pub fn with_capacity(bytes: usize, lone: usize) -> Text {
        Text {
            text: String::with_capacity(bytes),
            lone: Vec::with_capacity(lone),
            units: 0,
        }
    }

    pub fn push_str(&mut self, text: &str) {
        self.text.push_str(text);
        self.units += text.encode_utf16().count() as u64;
    }

    pub fn push_units(&mut self, units: impl IntoIterator<Item = u16>) {
        for decoded in char::decode_utf16(units) {
            self.units += decoded.as_ref().map_or(1, |c| c.len_utf16() as u64);
            let unit = match decoded {
                Ok(c) => {
                    self.text.push(c);
                    continue;
                }
                Err(lone) => lone.unpaired_surrogate(),
            };
            let run = self
                .text
                .bytes()
                .rev()
                .take_while(|byte| *byte == b'\\')
                .count();
            self.lone.push(self.text.len() as u32);
            if run % 2 == 0 {
                self.text.push('\\');
            }
            self.text.push_str(&format!("u{unit:04X}"));
        }
    }
}

/// The bytes [`Text`] makes of `units` at most, and its escapes of lone surrogates.
pub(crate) fn text_size(units: impl IntoIterator<Item = u16>) -> (u64, u64) {
    char::decode_utf16(units).fold((0, 0), |(bytes, lone), c| match c {
        Ok(c) => (bytes + c.len_utf8() as u64, lone),
        Err(_) => (bytes + 6, lone + 1),
    })
}
