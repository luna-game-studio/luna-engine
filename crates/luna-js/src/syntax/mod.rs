//! luna's JavaScript front end: it reads ECMAScript 2025 with Annex B from WTF-8 text into a
//! syntax tree with oxc's node names, recursing under one bound of the tree's depth, in an
//! arena that takes its memory from a [`Budget`] and charges its work there as it reads. It
//! uses nothing of the engine but `luna-js-num`, and the compiler and the script host read
//! JavaScript through it as the engine does.

#![forbid(unsafe_code)]

mod arena;
pub mod ast;
mod ident_tables;
mod lexer;
pub mod module;
pub mod nodes;
mod parser;
pub mod scope;
mod source;
pub mod visit;

pub use arena::{Arena, Box, Budget, Exhausted, Unbounded, Vec};
pub use ast::Span;
pub use lexer::{Cooked, cook_string, cook_template};
pub use parser::{ASYNC_CALL_UNITS, FUNCTION_UNITS, MAX_DEPTH, OPTIONAL_UNITS};
pub use scope::Analysis;
pub use source::{LineColumn, Source, SourceError, push_utf16, wtf8_len};

/// What a text is parsed as.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal {
    /// A script.
    Script,
    /// A module whose top level may also `return`, as the body of an async function would:
    /// the code `script.eval` runs, whose imports the host moves out of the body.
    ModuleWithReturn,
    /// A module: strict, with `import`, `export` and `await` at its top level.
    Module,
    /// The code given to `eval`, strict when the call is in strict code or the eval is
    /// indirect from strict code.
    Eval {
        /// Whether the code around the call is strict.
        strict: bool,
    },
    /// The parameters of a function made from text, alone, without their parentheses.
    FunctionParameters {
        /// The function's kind.
        kind: FunctionKind,
    },
    /// The body of a function made from text, alone, without its braces.
    FunctionBody {
        /// The function's kind.
        kind: FunctionKind,
    },
}

/// Whether a function is a generator, async, both or neither.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FunctionKind {
    #[default]
    Normal,
    Generator,
    Async,
    AsyncGenerator,
}

/// What the code around an eval lets the eval's code use, which a script may not.
#[derive(Default, Clone, Copy)]
pub struct Context<'c> {
    /// `new.target`: the eval is called in a function that is not an arrow.
    pub new_target: bool,
    /// `super.x`: the eval is called in a method.
    pub super_property: bool,
    /// `super()`: the eval is called in a derived class's constructor.
    pub super_call: bool,
    /// The eval is called in a class field's initialiser, where `arguments` is an error.
    pub in_field_initializer: bool,
    /// The eval is called in a function's parameters, so its `var`s are the parameters'.
    pub in_parameters: bool,
    /// Whether a class around the call declares the private name, given without its `#`.
    pub private: Option<&'c dyn Fn(&str) -> bool>,
    /// How many units deep the source may nest, where the native stack the embedder has
    /// left holds less than [`MAX_DEPTH`]: deeper, the parse ends out of stack.
    pub max_depth: Option<u32>,
}

impl std::fmt::Debug for Context<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("new_target", &self.new_target)
            .field("super_property", &self.super_property)
            .field("super_call", &self.super_call)
            .field("in_field_initializer", &self.in_field_initializer)
            .field("in_parameters", &self.in_parameters)
            .field("private", &self.private.is_some())
            .field("max_depth", &self.max_depth)
            .finish()
    }
}

/// Why a text is not a program.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SyntaxError {
    /// What is wrong, in luna's words.
    pub message: String,
    /// Where it is.
    pub span: Span,
}

/// Why a parse ended without a program.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Error {
    /// The text is not a program.
    Syntax(SyntaxError),
    /// The budget ran out: no error of the text.
    Exhausted(Exhausted),
}

impl From<Exhausted> for Error {
    fn from(exhausted: Exhausted) -> Error {
        Error::Exhausted(exhausted)
    }
}

/// An error as the parser passes it up: boxed, so that every result on the recursion's
/// frames is two words.
type Failure = std::boxed::Box<Error>;

impl From<Exhausted> for Failure {
    fn from(exhausted: Exhausted) -> Failure {
        Failure::new(Error::Exhausted(exhausted))
    }
}

/// A program and what its analysis found.
#[derive(Debug)]
pub struct Parsed<'a> {
    /// The tree.
    pub program: ast::Program<'a>,
    /// Its scopes, symbols and references.
    pub analysis: Analysis<'a>,
    /// How many bytes of the native stack the parse took at most beyond where it started,
    /// measured where it went deeper.
    pub stack_used: usize,
}

/// Parses `source` as `goal` in `context`, with the tree in `arena` and the room and the
/// work charged to `budget`.
pub fn parse<'a>(
    arena: &'a Arena,
    source: &'a Source<'_>,
    goal: Goal,
    context: &Context<'_>,
    budget: &mut dyn Budget,
) -> Result<Parsed<'a>, Error> {
    parser::parse(arena, source.text(), goal, context, budget).map_err(|error| *error)
}
