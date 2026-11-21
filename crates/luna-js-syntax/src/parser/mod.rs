//! The parser: recursive descent after official QuickJS's `js_parse_*` functions, returning
//! nodes where QuickJS emits bytecode. Arrows and destructuring assignments come from cover
//! grammars: a parenthesized list, or an object or array literal, is read once as an
//! expression and turned into parameters or a pattern when `=>` or `=` follows. Every
//! recursion counts against one bound of the tree's depth.

mod expr;
mod function;
mod module;
mod pattern;
mod stmt;

use super::arena::{Arena, Box, Budget, Exhausted, Vec};
use super::ast::*;
use super::lexer::{Kind, Lexer, Token, error, shorten};
use super::scope::{Builder, Declare, FxMap, ReferenceFlags, ScopeFlags, ScopeId, SymbolId};
use super::{Context, Failure, FunctionKind, Goal, Parsed};

/// How many units deep the tree may be.
pub const MAX_DEPTH: u32 = 1024;

/// The units a function, an arrow or a class adds, since the compiler's frame for one is
/// larger.
pub const FUNCTION_UNITS: u32 = 3;

/// The units a link of an optional chain (`?.`) adds, since the compiler takes a frame
/// more for it than for another link.
pub const OPTIONAL_UNITS: u32 = 2;

/// The units `async(…)` adds, read as either an async arrow's parameters or a call.
pub const ASYNC_CALL_UNITS: u32 = 2;

pub(super) type Result<T> = std::result::Result<T, Failure>;

/// What the code being parsed may use, which changes at function boundaries.
#[derive(Clone, Copy, Debug, Default)]
struct Scope {
    /// `yield` is an operator (a generator's body or parameters).
    r#yield: bool,
    /// `await` is an operator (an async function's body or parameters, a module's top).
    r#await: bool,
    /// `await` is reserved without being an operator (a class static block).
    await_reserved: bool,
    /// `return` may stand here.
    r#return: bool,
    /// `new.target` may stand here.
    new_target: bool,
    /// `super.x` may stand here.
    super_property: bool,
    /// `super()` may stand here.
    super_call: bool,
    /// `arguments` is an error here (a field's initialiser, a static block).
    no_arguments: bool,
    /// The parameters are being read: `yield` and `await` expressions are errors.
    in_parameters: bool,
    /// Inside a function's body, not at the top of a script or module.
    in_function: bool,
}

/// A label in force: its name and whether it labels a loop.
#[derive(Clone, Copy)]
struct Label<'a> {
    name: &'a str,
    is_loop: bool,
}

/// Where breaks and continues may go, which a function boundary resets.
#[derive(Clone, Copy, Default)]
struct Jumps {
    /// Labels in force are `labels[labels_from..]`.
    labels_from: usize,
    /// Inside a loop.
    in_loop: bool,
    /// Inside a loop or a switch.
    in_breakable: bool,
}

/// What the cover grammars found that is valid only once the expression they read is
/// turned into a pattern or parameters.
#[derive(Clone, Copy, Default)]
struct Cover {
    /// `{ a = 1 }`, valid only as a pattern.
    initializer: Option<Span>,
    /// A second `__proto__: x` in an object literal, valid only as a pattern.
    duplicate_proto: Option<Span>,
}

impl Cover {
    fn first(&self) -> Option<(Span, &'static str)> {
        let initializer = self
            .initializer
            .map(|span| (span, "invalid shorthand property initializer"));
        let proto = self
            .duplicate_proto
            .map(|span| (span, "duplicate __proto__ property in an object literal"));
        match (initializer, proto) {
            (Some(a), Some(b)) => Some(if a.0.start <= b.0.start { a } else { b }),
            (a, b) => a.or(b),
        }
    }

    fn merge(&mut self, other: Cover) {
        self.initializer = self.initializer.or(other.initializer);
        self.duplicate_proto = self.duplicate_proto.or(other.duplicate_proto);
    }
}

/// A class being parsed: its private names and those it refers to.
struct ClassPrivates<'a> {
    /// Each private name declared, with whether it is static and which accessors it has
    /// (1 a getter, 2 a setter, 3 anything else).
    declared: FxMap<&'a str, (bool, u8)>,
    /// Private names referred to, with where.
    referred: Vec<'a, (&'a str, Span)>,
}

pub(super) struct Parser<'a, 'b> {
    arena: &'a Arena,
    budget: &'b mut dyn Budget,
    lex: Lexer<'a>,
    scopes: Builder<'a>,
    context: &'b Context<'b>,
    goal: Goal,
    module: bool,
    depth: u32,
    scope: Scope,
    jumps: Jumps,
    labels: Vec<'a, Label<'a>>,
    /// Where the labels of the statement about to be read start, when it is a label's
    /// body: a loop there is the loop of each.
    label_chain: Option<usize>,
    cover: Cover,
    /// The start of the assignment expression being read: an arrow may start only there.
    assign_start: u32,
    /// The first `yield` or `await` expression, or `await` as an identifier, read since
    /// the cover of an arrow's parameters began.
    yield_or_await: Option<Span>,
    await_identifier: Option<Span>,
    /// Literals whose spread is followed by a comma, which no pattern allows, by start.
    rest_with_comma: FxMap<u32, ()>,
    /// Identifiers written in parentheses as assignment targets, by start: no binding.
    parenthesized_targets: FxMap<u32, ()>,
    classes: Vec<'a, ClassPrivates<'a>>,
    /// `export default` lets a function or class declaration go without a name.
    anonymous_default: bool,
    /// The statement being read is the body of an `if`, a loop or a `with`.
    in_clause: bool,
    /// Where the native stack was when the parse started, and the lowest it went at a
    /// recursion.
    stack_top: usize,
    stack_low: usize,
}

/// Parses `text` as `goal`.
pub(super) fn parse<'a>(
    arena: &'a Arena,
    text: &'a [u8],
    goal: Goal,
    context: &Context<'_>,
    budget: &mut dyn Budget,
) -> Result<Parsed<'a>> {
    let module = matches!(goal, Goal::Module | Goal::ModuleWithReturn);
    let here = 0u8;
    let stack_top = std::hint::black_box(&here) as *const u8 as usize;
    let mut parser = Parser {
        stack_top,
        stack_low: stack_top,
        arena,
        budget,
        lex: Lexer::new(text, arena),
        scopes: Builder::new(arena),
        context,
        goal,
        module,
        depth: 0,
        scope: Scope::default(),
        jumps: Jumps::default(),
        labels: arena.vec(),
        label_chain: None,
        cover: Cover::default(),
        assign_start: u32::MAX,
        yield_or_await: None,
        await_identifier: None,
        rest_with_comma: FxMap::default(),
        parenthesized_targets: FxMap::default(),
        classes: arena.vec(),
        anonymous_default: false,
        in_clause: false,
    };
    parser.lex.html_comments = !module;
    let program = parser.program()?;
    parser.scopes.resolve(parser.arena, parser.budget)?;
    let stack_used = parser.stack_top.saturating_sub(parser.stack_low);
    let analysis = parser.scopes.analysis;
    Ok(Parsed {
        program,
        analysis,
        stack_used,
    })
}

/// The message of a token that is not what the grammar allows there.
fn unexpected(token: &Token) -> &'static str {
    match token.kind {
        Kind::Eof => "unexpected end of input",
        Kind::String => "unexpected string",
        Kind::Number | Kind::BigInt => "unexpected number",
        Kind::Template => "unexpected template",
        Kind::Ident => "unexpected identifier",
        _ => "unexpected token",
    }
}

impl<'a, 'b> Parser<'a, 'b> {
    // The tokens.

    fn kind(&self) -> Kind {
        self.lex.token.kind
    }

    fn at(&self, kind: Kind) -> bool {
        self.lex.token.kind == kind
    }

    fn token(&self) -> Token<'a> {
        self.lex.token
    }

    fn start(&self) -> u32 {
        self.lex.token.start
    }

    fn prev_end(&self) -> u32 {
        self.lex.prev_end
    }

    fn span_from(&self, start: u32) -> Span {
        Span::new(start, self.lex.prev_end)
    }

    fn next(&mut self) -> Result<()> {
        self.lex.next(self.budget)
    }

    fn peek(&mut self) -> Result<Token<'a>> {
        self.lex.peek(self.budget)
    }

    /// Consumes the token if it is `kind`.
    fn eat(&mut self, kind: Kind) -> Result<bool> {
        match self.at(kind) {
            true => self.next().map(|()| true),
            false => Ok(false),
        }
    }

    fn expect(&mut self, kind: Kind) -> Result<()> {
        match self.at(kind) {
            true => self.next(),
            false => self.unexpected(),
        }
    }

    #[cold]
    #[inline(never)]
    fn unexpected<T>(&self) -> Result<T> {
        let token = self.token();
        let message = match (token.kind, token.name) {
            (Kind::Ident | Kind::PrivateName, name) if !name.is_empty() => {
                format!("unexpected token: '{}'", shorten(name))
            }
            _ => unexpected(&token).to_string(),
        };
        error(message, token.start, token.end.max(token.start))
    }

    #[cold]
    #[inline(never)]
    fn error_at<T>(&self, span: Span, message: impl Into<String>) -> Result<T> {
        error(message, span.start, span.end)
    }

    /// Whether the token is the identifier `name` spelled without escapes.
    fn at_word(&self, name: &str) -> bool {
        let token = &self.lex.token;
        token.kind == Kind::Ident && !token.escaped && token.name == name
    }

    /// Ends a statement: a `;`, or one inserted before a `}`, the end, or a line break.
    fn semicolon(&mut self) -> Result<()> {
        if self.eat(Kind::Semi)? {
            return Ok(());
        }
        let token = self.token();
        if token.kind == Kind::RBrace || token.kind == Kind::Eof || token.newline_before {
            return Ok(());
        }
        self.unexpected()
    }

    /// Whether a semicolon would be inserted before the token.
    fn can_insert_semicolon(&self) -> bool {
        let token = &self.lex.token;
        matches!(token.kind, Kind::Semi | Kind::RBrace | Kind::Eof) || token.newline_before
    }

    fn strict(&self) -> bool {
        self.lex.strict
    }

    // Memory.

    fn alloc<T>(&mut self, value: T) -> Result<Box<'a, T>> {
        Ok(self.arena.alloc(self.budget, value)?)
    }

    fn vec<T>(&self) -> Vec<'a, T> {
        self.arena.vec()
    }

    fn push<T>(&mut self, list: &mut Vec<'a, T>, value: T) -> Result<()> {
        Ok(self.arena.push(self.budget, list, value)?)
    }

    /// Records `key` in `map`, taking the room of the table's growth first.
    fn remember<K: std::hash::Hash + Eq, V>(
        budget: &mut dyn Budget,
        map: &mut FxMap<K, V>,
        key: K,
        value: V,
    ) -> Result<Option<V>> {
        Ok(super::scope::insert(budget, map, key, value)?)
    }

    // The depth.

    /// Goes `units` deeper, failing at the token where the tree gets too deep.
    fn enter(&mut self, units: u32) -> Result<()> {
        let here = 0u8;
        let at = std::hint::black_box(&here) as *const u8 as usize;
        self.stack_low = self.stack_low.min(at);
        self.depth += units;
        if self.depth > MAX_DEPTH {
            let token = self.token();
            return error("the source is nested too deeply", token.start, token.end);
        }
        match self.context.max_depth {
            Some(max) if self.depth > max => Err(Exhausted::Stack.into()),
            _ => Ok(()),
        }
    }

    fn leave(&mut self, units: u32) {
        self.depth -= units;
    }

    // Scopes.

    fn enter_scope(&mut self, flags: ScopeFlags, start: u32) -> Result<ScopeId> {
        let mut flags = flags;
        if self.strict() {
            flags.insert(ScopeFlags::StrictMode);
        }
        Ok(self.scopes.enter(self.arena, self.budget, flags, start)?)
    }

    fn exit_scope(&mut self) {
        let end = self.lex.prev_end;
        self.scopes.exit(end);
    }

    fn declare(&mut self, name: &'a str, span: Span, what: Declare) -> Result<SymbolId> {
        self.scopes
            .declare(self.arena, self.budget, name, span, what)
    }

    fn reference(
        &mut self,
        name: &'a str,
        span: Span,
        flags: ReferenceFlags,
    ) -> Result<IdentifierReference<'a>> {
        let id = self
            .scopes
            .reference(self.arena, self.budget, name, span, flags)?;
        Ok(IdentifierReference {
            span,
            name,
            reference_id: std::cell::Cell::new(Some(id)),
        })
    }

    // The program.

    fn program(&mut self) -> Result<Program<'a>> {
        let goal = self.goal;
        let mut flags = ScopeFlags::Top;
        let module = matches!(goal, Goal::Module | Goal::ModuleWithReturn);
        let mut strict = module || goal == Goal::Eval { strict: true };
        if module {
            flags.insert(ScopeFlags::Module);
        }
        if matches!(goal, Goal::Eval { .. }) {
            flags.insert(ScopeFlags::Eval);
        }
        let function_kind = match goal {
            Goal::FunctionParameters { kind } | Goal::FunctionBody { kind } => Some(kind),
            _ => None,
        };
        if let Some(kind) = function_kind {
            flags = ScopeFlags::Function;
            if matches!(kind, FunctionKind::Generator | FunctionKind::AsyncGenerator) {
                flags.insert(ScopeFlags::Generator);
            }
            if matches!(kind, FunctionKind::Async | FunctionKind::AsyncGenerator) {
                flags.insert(ScopeFlags::Async);
            }
        }
        self.lex.strict = strict;
        let scope_id = self.enter_scope(flags, 0)?;
        if strict {
            self.scopes.set_flag(scope_id, ScopeFlags::StrictMode);
        }
        self.scope = Scope {
            r#await: module,
            r#return: goal == Goal::ModuleWithReturn,
            ..Scope::default()
        };
        if matches!(goal, Goal::Eval { .. }) {
            let context = self.context;
            self.scope.new_target = context.new_target;
            self.scope.super_property = context.super_property;
            self.scope.super_call = context.super_call;
            self.scope.no_arguments = context.in_field_initializer;
            self.scope.in_function = context.new_target;
        }
        let hashbang = match goal {
            Goal::Script | Goal::ModuleWithReturn | Goal::Module | Goal::Eval { .. } => {
                self.lex.skip_hashbang();
                let end = self.lex.position();
                (end > 0).then(|| Hashbang {
                    span: Span::new(0, end),
                    value: &self.lex.text()[2..end as usize],
                })
            }
            _ => None,
        };
        self.next()?;
        let mut directives = self.vec();
        let mut body = self.vec();
        if let Some(kind) = function_kind {
            self.function_from_text(goal, kind, &mut body)?;
        } else {
            if self.directives(&mut directives)? {
                strict = true;
                self.scopes.set_flag(scope_id, ScopeFlags::StrictMode);
            }
            let _ = strict;
            while !self.at(Kind::Eof) {
                let statement = match self.module {
                    true => self.module_item()?,
                    false => self.statement_list_item()?,
                };
                self.push(&mut body, statement)?;
            }
        }
        let end = self.lex.text().len() as u32;
        self.scopes.exit(end);
        if self.module {
            self.check_exports(&body)?;
        }
        let lines = std::mem::replace(&mut self.lex.lines, self.arena.vec());
        Ok(Program {
            span: Span::new(0, end),
            source_text: self.lex.text(),
            lines,
            module: self.module,
            hashbang,
            directives,
            body,
            scope_id: std::cell::Cell::new(Some(scope_id)),
        })
    }

    /// Reads a directive prologue into `directives`; whether it makes the code strict. The
    /// prologue is read twice, as QuickJS does: once to find `"use strict"`, then again in
    /// the mode it sets, so that a legacy octal escape before it is an error too.
    fn directives(&mut self, directives: &mut Vec<'a, Directive<'a>>) -> Result<bool> {
        let mark = self.lex.mark();
        let mut use_strict = false;
        while self.at(Kind::String) {
            let token = self.token();
            let raw = &self.lex.text()[token.start as usize + 1..token.end as usize - 1];
            self.next()?;
            let ends = match self.kind() {
                Kind::Semi | Kind::RBrace | Kind::Eof => true,
                _ => self.token().newline_before && !continues_expression(self.kind()),
            };
            if !ends {
                break;
            }
            self.eat(Kind::Semi)?;
            use_strict |= raw == b"use strict";
        }
        let strict = use_strict && !self.lex.strict;
        if strict {
            self.lex.strict = true;
        }
        self.lex.reset(mark);
        if strict {
            // Read the token again in strict mode.
            self.lex.relex(self.budget)?;
        }
        while self.at(Kind::String) {
            let token = self.token();
            let raw = &self.lex.text()[token.start as usize + 1..token.end as usize - 1];
            let mark = self.lex.mark();
            self.next()?;
            let ends = match self.kind() {
                Kind::Semi | Kind::RBrace | Kind::Eof => true,
                _ => self.token().newline_before && !continues_expression(self.kind()),
            };
            self.lex.reset(mark);
            if !ends {
                break;
            }
            let expression = StringLiteral {
                span: token.span(),
                raw,
            };
            self.next()?;
            self.eat(Kind::Semi)?;
            let directive = Directive {
                span: self.span_from(token.start),
                expression,
                directive: raw,
            };
            self.push(directives, directive)?;
        }
        Ok(use_strict)
    }
}

/// Whether a token after a string on a new line continues the expression the string
/// starts, so that no semicolon is inserted.
fn continues_expression(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Template
            | Kind::LParen
            | Kind::LBracket
            | Kind::Dot
            | Kind::QuestionDot
            | Kind::Question
            | Kind::Comma
            | Kind::In
            | Kind::Instanceof
    ) || kind.is_assign()
        || expr::binary_precedence(kind).is_some()
}
