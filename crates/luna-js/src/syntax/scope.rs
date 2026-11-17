//! Scopes, symbols and references, as official QuickJS's parser makes them: each scope when
//! the parser enters it, each binding where its declaration is parsed, each identifier
//! reference with its scope.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use super::Failure;
use super::arena::{Arena, Budget, Exhausted, Vec};
use super::ast::Span;
use super::lexer::{error, shorten};

macro_rules! id {
    ($name:ident) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
        pub struct $name(u32);

        impl $name {
            pub fn new(index: usize) -> $name {
                $name(index as u32)
            }

            pub fn index(self) -> usize {
                self.0 as usize
            }
        }
    };
}

id!(ScopeId);
id!(SymbolId);
id!(ReferenceId);

macro_rules! flags {
    ($name:ident: $repr:ty { $($(#[$doc:meta])* $flag:ident = $bit:expr),* $(,)? }) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
        pub struct $name($repr);

        #[allow(non_upper_case_globals)]
        impl $name {
            $($(#[$doc])* pub const $flag: $name = $name(1 << $bit);)*

            pub const fn empty() -> $name {
                $name(0)
            }

            pub const fn contains(self, other: $name) -> bool {
                self.0 & other.0 == other.0
            }

            pub const fn intersects(self, other: $name) -> bool {
                self.0 & other.0 != 0
            }

            pub fn insert(&mut self, other: $name) {
                self.0 |= other.0;
            }

            pub fn remove(&mut self, other: $name) {
                self.0 &= !other.0;
            }

            pub const fn bits(self) -> $repr {
                self.0
            }
        }

        impl std::ops::BitOr for $name {
            type Output = $name;
            fn bitor(self, other: $name) -> $name {
                $name(self.0 | other.0)
            }
        }

        impl std::ops::BitOrAssign for $name {
            fn bitor_assign(&mut self, other: $name) {
                self.0 |= other.0;
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let mut names = std::vec::Vec::new();
                $(if self.contains($name::$flag) { names.push(stringify!($flag)); })*
                write!(f, "{}({})", stringify!($name), names.join(" | "))
            }
        }
    };
}

flags!(ScopeFlags: u32 {
    StrictMode = 0,
    Top = 1,
    Function = 2,
    Arrow = 3,
    ClassStaticBlock = 4,
    Class = 5,
    CatchClause = 6,
    Constructor = 7,
    GetAccessor = 8,
    SetAccessor = 9,
    /// The body of a function whose parameters are not plain: its `var`s are an
    /// environment apart from the parameters.
    FunctionBody = 10,
    /// A class field's initialiser, evaluated as a method's body would be.
    FieldInitializer = 11,
    /// A direct `eval` is called in this scope.
    ContainsEval = 12,
    /// The scope is inside a `with`, so names in it resolve at run time.
    InWith = 13,
    /// The body of a `with`.
    With = 14,
    Module = 15,
    Generator = 16,
    Async = 17,
    /// A function or arrow's own name, between it and the scope around (a named
    /// function expression's or a class's).
    Method = 18,
    /// The code of an eval: its scope is the eval's, around which the caller's are.
    Eval = 19,
    /// A catch clause whose parameter is a pattern, not a name: a `var` of a name it binds
    /// is an error.
    CatchPattern = 20,
});

impl ScopeFlags {
    pub fn is_strict_mode(self) -> bool {
        self.contains(ScopeFlags::StrictMode)
    }

    pub fn is_top(self) -> bool {
        self.contains(ScopeFlags::Top)
    }

    pub fn is_function(self) -> bool {
        self.contains(ScopeFlags::Function)
    }

    pub fn is_arrow(self) -> bool {
        self.contains(ScopeFlags::Arrow)
    }

    pub fn is_class_static_block(self) -> bool {
        self.contains(ScopeFlags::ClassStaticBlock)
    }

    /// Whether `var`s declared in this scope belong to it: a function's, the top's, a
    /// static block's or a field initialiser's.
    pub fn is_var(self) -> bool {
        self.intersects(
            ScopeFlags::Top
                | ScopeFlags::Function
                | ScopeFlags::ClassStaticBlock
                | ScopeFlags::FieldInitializer
                | ScopeFlags::FunctionBody,
        )
    }
}

flags!(SymbolFlags: u32 {
    /// `var`, or a function declared where `var`s are.
    FunctionScopedVariable = 0,
    /// `let`.
    BlockScopedVariable = 1,
    /// `const`.
    ConstVariable = 2,
    Class = 3,
    CatchVariable = 4,
    Function = 5,
    Import = 6,
    Parameter = 7,
    /// A named function expression's own name, which every other binding of the name in
    /// the function hides.
    FunctionName = 8,
    /// A class's own immutable binding of its name, in the class's scope.
    ClassName = 9,
    /// A function declared in a block of sloppy code that is also a `var` of its function
    /// (Annex B): the block's binding; the `var` is the symbol [`Analysis::annex_b_var`]
    /// gives.
    AnnexB = 10,
    /// A `var` or function of a body whose parameters are not plain, named as a parameter:
    /// it starts with the parameter's value.
    StartsWithParameter = 11,
    /// A top-level `var` or function of a script: a property of the global object.
    Global = 12,
    /// A function other than the one whose scope holds it refers to it.
    Captured = 13,
    /// A `var` made for an Annex B block function, where no other declaration binds the
    /// name.
    AnnexBVar = 14,
});

impl SymbolFlags {
    pub fn is_var(self) -> bool {
        self.contains(SymbolFlags::FunctionScopedVariable)
    }

    pub fn is_const(self) -> bool {
        self.contains(SymbolFlags::ConstVariable)
    }

    pub fn is_lexical(self) -> bool {
        self.intersects(
            SymbolFlags::BlockScopedVariable
                | SymbolFlags::ConstVariable
                | SymbolFlags::Class
                | SymbolFlags::ClassName,
        ) || (self.contains(SymbolFlags::Function) && !self.is_var())
    }
}

flags!(ReferenceFlags: u8 {
    Read = 0,
    Write = 1,
});

impl ReferenceFlags {
    pub fn is_read(self) -> bool {
        self.contains(ReferenceFlags::Read)
    }

    pub fn is_write(self) -> bool {
        self.contains(ReferenceFlags::Write)
    }
}

/// A scope.
#[derive(Debug)]
pub struct Scope<'a> {
    pub parent: Option<ScopeId>,
    pub flags: ScopeFlags,
    pub span: Span,
    /// Its bindings in the order they were declared.
    pub bindings: Vec<'a, (&'a str, SymbolId)>,
}

/// A binding.
#[derive(Debug, Clone, Copy)]
pub struct Symbol<'a> {
    pub name: &'a str,
    pub flags: SymbolFlags,
    pub scope: ScopeId,
    pub span: Span,
}

/// An identifier that refers to a binding, or to a global when nothing declares it.
#[derive(Debug, Clone, Copy)]
pub struct Reference<'a> {
    pub name: &'a str,
    pub scope: ScopeId,
    pub span: Span,
    pub flags: ReferenceFlags,
    /// The binding it resolves to, or `None` for a global or a name resolved at run time.
    pub symbol: Option<SymbolId>,
    /// The reference was read again as a binding (an arrow's parameter).
    pub removed: bool,
}

impl Reference<'_> {
    pub fn symbol_id(&self) -> Option<SymbolId> {
        self.symbol
    }

    pub fn is_read(&self) -> bool {
        self.flags.is_read()
    }

    pub fn is_write(&self) -> bool {
        self.flags.is_write()
    }
}

/// FxHash, for the tables keyed by names.
#[derive(Default, Clone, Copy)]
pub(super) struct FxHasher(u64);

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    fn write_u64(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn write_u32(&mut self, word: u32) {
        self.write_u64(u64::from(word));
    }

    fn write_usize(&mut self, word: usize) {
        self.write_u64(word as u64);
    }

    fn write_u8(&mut self, byte: u8) {
        self.write_u64(u64::from(byte));
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

pub(super) type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

/// Inserts into `map`, taking the room of a larger table first when it would grow: the
/// table's capacity rounded up to its buckets, with a control byte each, and the control
/// group and alignment past them.
pub(super) fn insert<K: std::hash::Hash + Eq, V>(
    budget: &mut dyn Budget,
    map: &mut FxMap<K, V>,
    key: K,
    value: V,
) -> Result<Option<V>, Exhausted> {
    if map.len() == map.capacity() {
        let buckets = ((map.capacity() + 1) * 8 / 7).next_power_of_two().max(4) * 2;
        budget.take(buckets * (size_of::<(K, V)>() + 1) + 32)?;
        map.reserve(map.capacity().max(3));
    }
    Ok(map.insert(key, value))
}

/// The scopes, symbols and references of a program.
#[derive(Debug)]
pub struct Analysis<'a> {
    pub(super) scopes: Vec<'a, Scope<'a>>,
    pub(super) symbols: Vec<'a, Symbol<'a>>,
    pub(super) references: Vec<'a, Reference<'a>>,
    /// The binding of each name in each scope.
    pub(super) names: FxMap<(ScopeId, &'a str), SymbolId>,
    /// The `var` each Annex B block function is also, by the block's symbol.
    pub(super) annex_b: FxMap<SymbolId, SymbolId>,
    /// Where each direct `eval`'s call starts, and its scope, in source order.
    pub(super) eval_calls: Vec<'a, (u32, ScopeId)>,
    /// For each `var` symbol, the innermost scope of its declarations: the one made last,
    /// since a scope is open while what it holds is read.
    var_reach: FxMap<SymbolId, ScopeId>,
    /// The block functions of sloppy code, each perhaps also a `var` (Annex B).
    block_functions: Vec<'a, SymbolId>,
}

impl<'a> Analysis<'a> {
    pub(super) fn new(arena: &'a Arena) -> Analysis<'a> {
        Analysis {
            scopes: arena.vec(),
            symbols: arena.vec(),
            references: arena.vec(),
            names: FxMap::default(),
            annex_b: FxMap::default(),
            eval_calls: arena.vec(),
            var_reach: FxMap::default(),
            block_functions: arena.vec(),
        }
    }

    pub fn root_scope_id(&self) -> ScopeId {
        ScopeId(0)
    }

    pub fn scopes_len(&self) -> usize {
        self.scopes.len()
    }

    pub fn symbols_len(&self) -> usize {
        self.symbols.len()
    }

    pub fn references_len(&self) -> usize {
        self.references.len()
    }

    pub fn scope(&self, scope: ScopeId) -> &Scope<'a> {
        &self.scopes[scope.index()]
    }

    pub fn scope_parent_id(&self, scope: ScopeId) -> Option<ScopeId> {
        self.scopes[scope.index()].parent
    }

    pub fn scope_flags(&self, scope: ScopeId) -> ScopeFlags {
        self.scopes[scope.index()].flags
    }

    /// The scope and those around it, innermost first.
    pub fn ancestors(&self, scope: ScopeId) -> impl Iterator<Item = ScopeId> + '_ {
        std::iter::successors(Some(scope), |scope| self.scope_parent_id(*scope))
    }

    /// The bindings of `scope`, in the order they were declared.
    pub fn get_bindings(&self, scope: ScopeId) -> impl Iterator<Item = (&'a str, SymbolId)> + '_ {
        self.scopes[scope.index()].bindings.iter().copied()
    }

    /// The binding of `name` in `scope` itself.
    pub fn get_binding(&self, scope: ScopeId, name: &str) -> Option<SymbolId> {
        self.names.get(&(scope, name)).copied()
    }

    pub fn symbol(&self, symbol: SymbolId) -> &Symbol<'a> {
        &self.symbols[symbol.index()]
    }

    pub fn symbol_name(&self, symbol: SymbolId) -> &'a str {
        self.symbols[symbol.index()].name
    }

    pub fn symbol_flags(&self, symbol: SymbolId) -> SymbolFlags {
        self.symbols[symbol.index()].flags
    }

    pub fn symbol_scope_id(&self, symbol: SymbolId) -> ScopeId {
        self.symbols[symbol.index()].scope
    }

    pub fn symbol_span(&self, symbol: SymbolId) -> Span {
        self.symbols[symbol.index()].span
    }

    pub fn get_reference(&self, reference: ReferenceId) -> &Reference<'a> {
        &self.references[reference.index()]
    }

    /// Every reference, removed ones included.
    pub fn references(&self) -> impl Iterator<Item = (ReferenceId, &Reference<'a>)> + '_ {
        self.references
            .iter()
            .enumerate()
            .map(|(index, reference)| (ReferenceId::new(index), reference))
    }

    /// Whether a function other than its own refers to `symbol`.
    pub fn captured(&self, symbol: SymbolId) -> bool {
        self.symbol_flags(symbol).contains(SymbolFlags::Captured)
    }

    /// Where each direct `eval`'s call starts, and its scope, in source order.
    pub fn eval_calls(&self) -> &[(u32, ScopeId)] {
        &self.eval_calls
    }

    /// The `var` an Annex B block function also is, by the block's symbol; `None` for a
    /// block function that is no `var` (strict code, or a lexical binding between).
    pub fn annex_b_var(&self, symbol: SymbolId) -> Option<SymbolId> {
        self.annex_b.get(&symbol).copied()
    }

    /// Each Annex B block function that is also a `var`, by its block's symbol, with the
    /// `var`'s.
    pub fn annex_b_vars(&self) -> impl Iterator<Item = (SymbolId, SymbolId)> + '_ {
        self.annex_b.iter().map(|(block, var)| (*block, *var))
    }

    /// The scope of the body of the function whose scope is `function`, when its parameters
    /// are not plain: the body's `var`s are an environment apart from the parameters.
    pub fn body_scope(&self, function: ScopeId) -> Option<ScopeId> {
        // The parameters' own scopes come first, then the body's.
        let after = (function.index() + 1..self.scopes.len()).map(ScopeId::new);
        let mut inside = after.take_while(|scope| self.ancestors(*scope).any(|up| up == function));
        inside.find(|scope| {
            self.scope_parent_id(*scope) == Some(function)
                && self.scope_flags(*scope).contains(ScopeFlags::FunctionBody)
        })
    }

    /// The scope whose `var`s `scope`'s are: the nearest function, static block, field
    /// initialiser or top around it, or it.
    pub fn function_scope(&self, scope: ScopeId) -> ScopeId {
        self.ancestors(scope)
            .find(|scope| {
                let flags = self.scope_flags(*scope);
                flags.is_var() && !flags.contains(ScopeFlags::FunctionBody)
            })
            .unwrap_or(ScopeId(0))
    }
}

/// What the parser declares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Declare {
    Var,
    Let,
    Const,
    /// A class declaration's binding in the scope around it.
    Class,
    /// A class's own binding of its name, in its scope.
    ClassName,
    /// A function declaration.
    Function,
    /// A generator's or an async function's declaration, which stays lexical in a block.
    GeneratorOrAsync,
    /// A named function expression's own name.
    FunctionName,
    Parameter,
    CatchParameter,
    Import,
}

impl Declare {
    fn flags(self) -> SymbolFlags {
        match self {
            Declare::Var => SymbolFlags::FunctionScopedVariable,
            Declare::Let => SymbolFlags::BlockScopedVariable,
            Declare::Const => SymbolFlags::ConstVariable,
            Declare::Class => SymbolFlags::Class,
            Declare::ClassName => SymbolFlags::ClassName | SymbolFlags::ConstVariable,
            Declare::Function | Declare::GeneratorOrAsync => SymbolFlags::Function,
            Declare::FunctionName => SymbolFlags::FunctionName,
            Declare::Parameter => SymbolFlags::Parameter | SymbolFlags::FunctionScopedVariable,
            Declare::CatchParameter => SymbolFlags::CatchVariable,
            Declare::Import => SymbolFlags::Import | SymbolFlags::ConstVariable,
        }
    }
}

/// Builds an [`Analysis`] as the parser goes.
pub(super) struct Builder<'a> {
    pub analysis: Analysis<'a>,
    pub current: ScopeId,
}

impl<'a> Builder<'a> {
    pub(super) fn new(arena: &'a Arena) -> Builder<'a> {
        Builder {
            analysis: Analysis::new(arena),
            current: ScopeId(0),
        }
    }

    /// Enters a new scope inside the current one.
    pub(super) fn enter(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
        flags: ScopeFlags,
        start: u32,
    ) -> Result<ScopeId, Exhausted> {
        let parent = match self.analysis.scopes.is_empty() {
            true => None,
            false => Some(self.current),
        };
        let mut flags = flags;
        if let Some(parent) = parent {
            let around = self.analysis.scope_flags(parent);
            if around.intersects(ScopeFlags::With | ScopeFlags::InWith) {
                flags.insert(ScopeFlags::InWith);
            }
            if around.is_strict_mode() {
                flags.insert(ScopeFlags::StrictMode);
            }
        }
        let scope = Scope {
            parent,
            flags,
            span: Span::new(start, start),
            bindings: arena.vec(),
        };
        let id = ScopeId::new(self.analysis.scopes.len());
        arena.push(budget, &mut self.analysis.scopes, scope)?;
        self.current = id;
        Ok(id)
    }

    /// Leaves the current scope, which ends at `end`.
    pub(super) fn exit(&mut self, end: u32) {
        let scope = &mut self.analysis.scopes[self.current.index()];
        scope.span.end = end;
        self.current = scope.parent.unwrap_or(ScopeId(0));
    }

    pub(super) fn set_flag(&mut self, scope: ScopeId, flag: ScopeFlags) {
        self.analysis.scopes[scope.index()].flags.insert(flag);
    }

    /// Adds a symbol bound in `scope`, which the name's binding there becomes.
    pub(super) fn bind(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
        scope: ScopeId,
        name: &'a str,
        span: Span,
        flags: SymbolFlags,
    ) -> Result<SymbolId, Exhausted> {
        budget.charge(1)?;
        let id = SymbolId::new(self.analysis.symbols.len());
        let symbol = Symbol {
            name,
            flags,
            scope,
            span,
        };
        arena.push(budget, &mut self.analysis.symbols, symbol)?;
        let bindings = &mut self.analysis.scopes[scope.index()].bindings;
        arena.push(budget, bindings, (name, id))?;
        insert(budget, &mut self.analysis.names, (scope, name), id)?;
        Ok(id)
    }

    /// Declares `name` as `what` in the scope it belongs to, failing on a redeclaration
    /// ECMA-262 forbids.
    pub(super) fn declare(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
        name: &'a str,
        span: Span,
        what: Declare,
    ) -> Result<SymbolId, Failure> {
        let here = self.analysis.scope_flags(self.current);
        let var_like_function = here.is_var() && !here.contains(ScopeFlags::Module);
        match what {
            Declare::Var => self.declare_var(arena, budget, name, span, what.flags()),
            Declare::Function | Declare::GeneratorOrAsync if var_like_function => {
                let flags = SymbolFlags::Function | SymbolFlags::FunctionScopedVariable;
                self.declare_var(arena, budget, name, span, flags)
            }
            Declare::Parameter => {
                let scope = self.current;
                if let Some(existing) = self.analysis.get_binding(scope, name)
                    && !self
                        .analysis
                        .symbol_flags(existing)
                        .contains(SymbolFlags::FunctionName)
                {
                    return Ok(existing);
                }
                Ok(self.bind(arena, budget, scope, name, span, what.flags())?)
            }
            Declare::CatchParameter | Declare::FunctionName | Declare::ClassName => {
                Ok(self.bind(arena, budget, self.current, name, span, what.flags())?)
            }
            _ => self.declare_lexical(arena, budget, name, span, what),
        }
    }

    /// A `var`, or a function where `var`s are: a binding of the scope `var`s go to, which
    /// no lexical binding of the name may stand between.
    fn declare_var(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
        name: &'a str,
        span: Span,
        flags: SymbolFlags,
    ) -> Result<SymbolId, Failure> {
        let from = self.current;
        let mut scope = from;
        loop {
            let scope_flags = self.analysis.scope_flags(scope);
            if let Some(existing) = self.analysis.get_binding(scope, name) {
                let existing_flags = self.analysis.symbol_flags(existing);
                // A catch parameter that is a name lets a `var` of its name through.
                let catch_name = existing_flags.contains(SymbolFlags::CatchVariable)
                    && !scope_flags.contains(ScopeFlags::CatchPattern);
                if existing_flags.is_lexical() && !catch_name {
                    return redeclaration(name, span);
                }
                if existing_flags.contains(SymbolFlags::CatchVariable) && !catch_name {
                    return redeclaration(name, span);
                }
            }
            if scope_flags.is_var() {
                break;
            }
            scope = self.analysis.scope_parent_id(scope).unwrap_or(ScopeId(0));
            budget.charge(1)?;
        }
        let symbol = match self.analysis.get_binding(scope, name) {
            Some(existing)
                if !self
                    .analysis
                    .symbol_flags(existing)
                    .contains(SymbolFlags::FunctionName) =>
            {
                let symbol = &mut self.analysis.symbols[existing.index()];
                symbol.flags.insert(flags);
                existing
            }
            _ => {
                let mut flags = flags;
                let scope_flags = self.analysis.scope_flags(scope);
                if scope_flags.contains(ScopeFlags::FunctionBody)
                    && !flags.contains(SymbolFlags::Function)
                    && let Some(parameters) = self.analysis.scope_parent_id(scope)
                    && let Some(parameter) = self.analysis.get_binding(parameters, name)
                    && self
                        .analysis
                        .symbol_flags(parameter)
                        .contains(SymbolFlags::Parameter)
                {
                    flags.insert(SymbolFlags::StartsWithParameter);
                }
                if scope_flags.is_top()
                    && !scope_flags.intersects(ScopeFlags::Module | ScopeFlags::Eval)
                {
                    flags.insert(SymbolFlags::Global);
                }
                self.bind(arena, budget, scope, name, span, flags)?
            }
        };
        let reach = self.analysis.var_reach.get(&symbol).copied();
        if reach.is_none_or(|reach| reach < from) {
            insert(budget, &mut self.analysis.var_reach, symbol, from)?;
        }
        Ok(symbol)
    }

    /// A lexical binding of the current scope: no other binding of the name there, no
    /// parameter or catch parameter of it around a function's or a catch's body, and no
    /// `var` of it declared inside.
    fn declare_lexical(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
        name: &'a str,
        span: Span,
        what: Declare,
    ) -> Result<SymbolId, Failure> {
        let scope = self.current;
        let scope_flags = self.analysis.scope_flags(scope);
        let sloppy_block_function =
            what == Declare::Function && !scope_flags.is_strict_mode() && !scope_flags.is_var();
        if let Some(existing) = self.analysis.get_binding(scope, name) {
            let existing_flags = self.analysis.symbol_flags(existing);
            // Annex B lets plain functions of one block of sloppy code share a name.
            let both_plain = sloppy_block_function && existing_flags.contains(SymbolFlags::AnnexB);
            if !existing_flags.contains(SymbolFlags::FunctionName) && !both_plain {
                return redeclaration(name, span);
            }
        }
        if let Some(around) = self.analysis.scope_parent_id(scope)
            && let Some(outer) = self.analysis.get_binding(around, name)
        {
            let outer_flags = self.analysis.symbol_flags(outer);
            let body_of = |flag| scope_flags.contains(flag);
            let parameter =
                body_of(ScopeFlags::FunctionBody) && outer_flags.contains(SymbolFlags::Parameter);
            let catch_parameter = !scope_flags.is_function()
                && self
                    .analysis
                    .scope_flags(around)
                    .contains(ScopeFlags::CatchClause)
                && outer_flags.contains(SymbolFlags::CatchVariable);
            if parameter || catch_parameter {
                return redeclaration(name, span);
            }
        }
        // A `var` declared inside this scope has passed through it to the scope `var`s go to.
        if !scope_flags.is_var() {
            let mut var_scope = scope;
            while !self.analysis.scope_flags(var_scope).is_var() {
                var_scope = self
                    .analysis
                    .scope_parent_id(var_scope)
                    .unwrap_or(ScopeId(0));
                budget.charge(1)?;
            }
            if let Some(var) = self.analysis.get_binding(var_scope, name)
                && self
                    .analysis
                    .var_reach
                    .get(&var)
                    .is_some_and(|reach| *reach >= scope)
            {
                return redeclaration(name, span);
            }
        }
        let mut flags = what.flags();
        if sloppy_block_function {
            flags.insert(SymbolFlags::AnnexB);
        }
        let symbol = self.bind(arena, budget, scope, name, span, flags)?;
        if sloppy_block_function {
            arena.push(budget, &mut self.analysis.block_functions, symbol)?;
        }
        Ok(symbol)
    }

    /// Marks the current scope as one with a direct `eval`, whose call starts at `start`.
    pub(super) fn direct_eval(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
        start: u32,
    ) -> Result<(), Exhausted> {
        let scope = self.current;
        self.set_flag(scope, ScopeFlags::ContainsEval);
        arena.push(budget, &mut self.analysis.eval_calls, (start, scope))
    }

    /// Records a reference to `name` from the current scope.
    pub(super) fn reference(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
        name: &'a str,
        span: Span,
        flags: ReferenceFlags,
    ) -> Result<ReferenceId, Exhausted> {
        let id = ReferenceId::new(self.analysis.references.len());
        let reference = Reference {
            name,
            scope: self.current,
            span,
            flags,
            symbol: None,
            removed: false,
        };
        arena.push(budget, &mut self.analysis.references, reference)?;
        Ok(id)
    }

    /// Marks a reference as written, read, or both.
    pub(super) fn set_reference_flags(&mut self, reference: ReferenceId, flags: ReferenceFlags) {
        self.analysis.references[reference.index()].flags = flags;
    }

    /// Removes a reference the parser read again as a binding.
    pub(super) fn remove_reference(&mut self, reference: ReferenceId) {
        self.analysis.references[reference.index()].removed = true;
    }

    /// Moves what was made in `from` since the counts `scopes` and `references` into `to`:
    /// the scopes whose parent `from` was, the references made in `from`, and its direct
    /// evals from `start` on.
    pub(super) fn move_into(
        &mut self,
        from: ScopeId,
        to: ScopeId,
        (scopes, references, start): (usize, usize, u32),
    ) {
        let mut moved = false;
        for call in self.analysis.eval_calls.iter_mut().rev() {
            if call.0 < start {
                break;
            }
            if call.1 == from {
                call.1 = to;
                moved = true;
            }
        }
        if moved {
            self.set_flag(to, ScopeFlags::ContainsEval);
        }
        for (index, scope) in self.analysis.scopes.iter_mut().enumerate().skip(scopes) {
            if scope.parent == Some(from) && index != to.index() {
                scope.parent = Some(to);
            }
        }
        for reference in &mut self.analysis.references[references..] {
            if reference.scope == from {
                reference.scope = to;
            }
        }
    }
}

impl<'a> Builder<'a> {
    /// Resolves what the parse declared and referred: Annex B's block functions that are
    /// also `var`s, then each reference to the binding it names, walking its scopes
    /// outwards (a unit of work a scope), and the symbols closures capture.
    pub(super) fn resolve(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
    ) -> Result<(), Exhausted> {
        let functions = std::mem::replace(&mut self.analysis.block_functions, arena.vec());
        for &function in &functions {
            self.annex_b(arena, budget, function)?;
        }
        let analysis = &mut self.analysis;
        for index in 0..analysis.references.len() {
            let reference = analysis.references[index];
            if reference.removed {
                continue;
            }
            let mut scope = Some(reference.scope);
            let mut crossed_function = false;
            while let Some(here) = scope {
                budget.charge(1)?;
                if let Some(symbol) = analysis.get_binding(here, reference.name) {
                    analysis.references[index].symbol = Some(symbol);
                    if crossed_function {
                        analysis.symbols[symbol.index()]
                            .flags
                            .insert(SymbolFlags::Captured);
                    }
                    break;
                }
                let flags = analysis.scope_flags(here);
                // A function's `arguments` that it does not declare is its own object.
                if reference.name == "arguments" && flags.is_function() && !flags.is_arrow() {
                    break;
                }
                crossed_function |= flags.is_var();
                scope = analysis.scope_parent_id(here);
            }
        }
        Ok(())
    }

    /// Makes the block function `function` also a `var` of its function, unless a `var` of
    /// its name would be an error: a lexical binding of the name between, or a parameter.
    fn annex_b(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
        function: SymbolId,
    ) -> Result<(), Exhausted> {
        let analysis = &self.analysis;
        let symbol = *analysis.symbol(function);
        let mut scope = symbol.scope;
        loop {
            scope = analysis.scope_parent_id(scope).unwrap_or(ScopeId(0));
            budget.charge(1)?;
            let flags = analysis.scope_flags(scope);
            if let Some(other) = analysis.get_binding(scope, symbol.name) {
                let other_flags = analysis.symbol_flags(other);
                // A catch parameter that is a name lets a `var` of its name through.
                let catch_pattern = other_flags.contains(SymbolFlags::CatchVariable)
                    && flags.contains(ScopeFlags::CatchPattern);
                if other_flags.is_lexical()
                    || catch_pattern
                    || other_flags.contains(SymbolFlags::Parameter)
                {
                    return Ok(());
                }
            }
            if flags.is_var() {
                break;
            }
        }
        // A function's `arguments` is never a block function's twin.
        let var_flags = self.analysis.scope_flags(scope);
        if symbol.name == "arguments"
            && (var_flags.is_function() || var_flags.contains(ScopeFlags::FunctionBody))
        {
            return Ok(());
        }
        // The parameters of a body that is an environment of its own.
        if self
            .analysis
            .scope_flags(scope)
            .contains(ScopeFlags::FunctionBody)
            && let Some(parameters) = self.analysis.scope_parent_id(scope)
            && let Some(other) = self.analysis.get_binding(parameters, symbol.name)
            && self
                .analysis
                .symbol_flags(other)
                .contains(SymbolFlags::Parameter)
        {
            return Ok(());
        }
        let var = match self.analysis.get_binding(scope, symbol.name) {
            Some(var)
                if !self
                    .analysis
                    .symbol_flags(var)
                    .contains(SymbolFlags::FunctionName) =>
            {
                var
            }
            _ => {
                let mut flags = SymbolFlags::FunctionScopedVariable | SymbolFlags::AnnexBVar;
                let scope_flags = self.analysis.scope_flags(scope);
                if scope_flags.is_top()
                    && !scope_flags.intersects(ScopeFlags::Module | ScopeFlags::Eval)
                {
                    flags.insert(SymbolFlags::Global);
                }
                self.bind(arena, budget, scope, symbol.name, symbol.span, flags)?
            }
        };
        insert(budget, &mut self.analysis.annex_b, function, var)?;
        Ok(())
    }
}

/// The error of a binding ECMA-262 forbids to declare again.
fn redeclaration<T>(name: &str, span: Span) -> Result<T, Failure> {
    let message = format!(
        "invalid redefinition of lexical identifier '{}'",
        shorten(name)
    );
    error(message, span.start, span.end)
}
