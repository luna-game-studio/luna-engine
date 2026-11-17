//! Scopes, symbols and references, as official QuickJS's parser makes them: each scope when
//! the parser enters it, each binding where its declaration is parsed, each identifier
//! reference with its scope.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use super::arena::{Arena, Budget, Exhausted, Vec};
use super::ast::Span;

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
    /// A catch parameter's binding or a `var` of the same name in its block, whose
    /// initialiser in `for (var e = x in o)` assigns the parameter.
    ForInInitializer = 13,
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
}

impl<'a> Analysis<'a> {
    pub(super) fn new(arena: &'a Arena) -> Analysis<'a> {
        Analysis {
            scopes: arena.vec(),
            symbols: arena.vec(),
            references: arena.vec(),
            names: FxMap::default(),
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
            Declare::Function => SymbolFlags::Function,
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

    /// Declares `name` as `what` in the scope it belongs to.
    pub(super) fn declare(
        &mut self,
        arena: &'a Arena,
        budget: &mut dyn Budget,
        name: &'a str,
        span: Span,
        what: Declare,
    ) -> Result<SymbolId, Exhausted> {
        let scope = match what {
            Declare::Var => self.analysis.function_scope_for_var(self.current),
            _ => self.current,
        };
        if matches!(what, Declare::Var | Declare::Parameter)
            && let Some(existing) = self.analysis.get_binding(scope, name)
            && !self
                .analysis
                .symbol_flags(existing)
                .contains(SymbolFlags::FunctionName)
        {
            return Ok(existing);
        }
        self.bind(arena, budget, scope, name, span, what.flags())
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
    /// the scopes whose parent `from` was, and the references made in `from`.
    pub(super) fn move_into(
        &mut self,
        from: ScopeId,
        to: ScopeId,
        scopes: usize,
        references: usize,
    ) {
        for scope in &mut self.analysis.scopes[scopes..] {
            if scope.parent == Some(from) {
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

impl Analysis<'_> {
    /// The scope a `var` declared in `scope` belongs to: the nearest that holds `var`s.
    fn function_scope_for_var(&self, scope: ScopeId) -> ScopeId {
        self.ancestors(scope)
            .find(|scope| self.scope_flags(*scope).is_var())
            .unwrap_or(ScopeId(0))
    }
}
