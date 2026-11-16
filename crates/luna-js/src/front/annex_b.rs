//! Function declarations in the blocks of sloppy code (ECMA-262 B.3.2 and B.3.3): such a
//! function is a binding of its block, and also of a `var` of its function or script, its
//! twin, which takes the function's value when the declaration is evaluated. No twin is
//! made where a `var` of the name would be an early error (a `let`, `const`, class, block
//! function or destructured `catch` parameter of the name in a scope between, or a lexical
//! declaration of the function's own scope), where the name is a parameter, or where it is
//! `arguments` in a function that has an arguments object. A function that is the clause
//! of an `if` is in a block of its own.
//!
//! oxc's analysis binds such a function once, in the function's scope when that has no
//! binding of the name yet. This pass gives each a binding of its own in its block, makes
//! or finds the twin, takes away a binding the function alone made in the function's scope
//! when there is no twin, and resolves the references of those names again.

use std::collections::{HashMap, HashSet};

use oxc_ast::ast::{
    BindingPattern, CatchClause, FormalParameters, Function, IdentifierReference, IfStatement,
    Program, Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::{
    NodeId, Reference, ReferenceId, ScopeFlags, ScopeId, Scoping, SymbolFlags, SymbolId,
};

/// What the compiler needs to know of the functions declared in blocks of sloppy code.
#[derive(Default)]
pub(crate) struct BlockFunctions {
    /// The binding in its block of each such function, by the function's own scope.
    pub inner: HashMap<ScopeId, SymbolId>,
    /// The twin of each such binding that has one.
    pub twins: HashMap<SymbolId, SymbolId>,
    /// The twins this pass made, where no other declaration binds the name: in global code
    /// such a twin is made only where the realm lets it be.
    pub made: HashSet<SymbolId>,
}

/// Gives the block functions of `program` their bindings in their blocks and their twins.
pub(crate) fn block_functions(scoping: &mut Scoping, program: &Program) -> BlockFunctions {
    let mut found = Found {
        scoping,
        scopes: Vec::new(),
        functions: Vec::new(),
        clauses: HashSet::new(),
        parameters: HashSet::new(),
        destructured: HashSet::new(),
        references: Vec::new(),
    };
    found.visit_program(program);
    let Found {
        functions,
        parameters,
        destructured,
        references,
        ..
    } = found;
    let mut made = BlockFunctions::default();
    if functions.is_empty() {
        return made;
    }
    // Each function gets its binding in its block first, so that no other is taken for a
    // `var` of its function.
    let mut blocks = Vec::new();
    for function in &functions {
        let name = scoping.symbol_name(function.symbol).to_string();
        let block = match function.clause {
            true => {
                let block = scoping.add_scope(
                    Some(function.declared_in),
                    NodeId::DUMMY,
                    ScopeFlags::empty(),
                );
                scoping.set_scope_parent_id(function.scope, Some(block));
                block
            }
            false => function.declared_in,
        };
        let home = scoping.symbol_scope_id(function.symbol);
        let lexical =
            SymbolFlags::BlockScopedVariable | SymbolFlags::Class | SymbolFlags::CatchVariable;
        let home = if scoping.symbol_flags(function.symbol).intersects(lexical)
            && home != function.declared_in
        {
            // The clause's name is a `let`, a class or a `catch` parameter of its scope, which
            // oxc moved with it.
            scoping.move_binding_by_symbol_id(home, function.declared_in, function.symbol);
            function.declared_in
        } else {
            home
        };
        let made_here = scoping
            .get_binding(block, name.as_str().into())
            .filter(|bound| made.inner.values().any(|inner| inner == bound));
        let inner = if let Some(inner) = made_here {
            // Another declaration of the name in the same block.
            inner
        } else if home == block {
            function.symbol
        } else {
            let span = scoping.symbol_span(function.symbol);
            let flags = SymbolFlags::Function;
            let inner =
                scoping.create_symbol(span, name.as_str().into(), flags, block, NodeId::DUMMY);
            scoping.add_binding(block, name.as_str().into(), inner);
            // A binding of the function alone, which only its twin may take the place of.
            let alone = scoping.symbol_redeclarations(function.symbol).is_empty()
                && !parameters.contains(&function.symbol);
            if alone && scoping.get_binding(home, name.as_str().into()) == Some(function.symbol) {
                scoping.remove_binding(home, name.as_str().into());
            }
            inner
        };
        made.inner.insert(function.scope, inner);
        blocks.push((inner, block, name));
    }
    let mut names = HashSet::new();
    for (inner, block, name) in blocks {
        let var_scope = super::function_scope(scoping, block);
        let between = scoping.scope_ancestors(block).skip(1);
        let between: Vec<ScopeId> = between.take_while(|scope| *scope != var_scope).collect();
        let conflict = between.iter().any(|scope| {
            scoping
                .get_binding(*scope, name.as_str().into())
                .is_some_and(|bound| {
                    let flags = scoping.symbol_flags(bound);
                    !flags.contains(SymbolFlags::CatchVariable) || destructured.contains(&bound)
                })
        });
        let var_flags = scoping.scope_flags(var_scope);
        let arguments = name == "arguments"
            && var_flags.contains(ScopeFlags::Function)
            && !var_flags.contains(ScopeFlags::Arrow);
        let twin = match scoping.get_binding(var_scope, name.as_str().into()) {
            _ if conflict || arguments => None,
            None => {
                let span = scoping.symbol_span(inner);
                let flags = SymbolFlags::FunctionScopedVariable;
                let twin = scoping.create_symbol(
                    span,
                    name.as_str().into(),
                    flags,
                    var_scope,
                    NodeId::DUMMY,
                );
                scoping.add_binding(var_scope, name.as_str().into(), twin);
                made.made.insert(twin);
                Some(twin)
            }
            Some(bound) => {
                let flags = scoping.symbol_flags(bound);
                let lexical =
                    flags.intersects(SymbolFlags::BlockScopedVariable | SymbolFlags::Class);
                (!lexical && !parameters.contains(&bound)).then_some(bound)
            }
        };
        if let Some(twin) = twin {
            made.twins.insert(inner, twin);
        }
        names.insert(name);
    }
    for (reference, name) in references {
        if !names.contains(name) {
            continue;
        }
        let scope = scoping.get_reference(reference).scope_id();
        let now = scoping.find_binding(scope, name.into());
        let before = scoping.get_reference(reference).symbol_id();
        if now == before {
            continue;
        }
        match before {
            Some(symbol) => scoping.delete_resolved_reference(symbol, reference),
            None => scoping.delete_root_unresolved_reference(name.into(), reference),
        }
        match now {
            Some(symbol) => {
                scoping.get_reference_mut(reference).set_symbol_id(symbol);
                scoping.add_resolved_reference(symbol, reference);
            }
            None => {
                let old = scoping.get_reference(reference);
                let unresolved = Reference::new(old.node_id(), scope, old.flags());
                *scoping.get_reference_mut(reference) = unresolved;
                scoping.add_root_unresolved_reference(name.into(), reference);
            }
        }
    }
    made
}

/// A plain function declared in a block of sloppy code.
struct BlockFunction {
    /// What oxc bound its name to.
    symbol: SymbolId,
    /// The function's own scope.
    scope: ScopeId,
    /// The scope its declaration is in.
    declared_in: ScopeId,
    /// Whether it is the clause of an `if`.
    clause: bool,
}

/// What the pass reads from the program.
struct Found<'s, 'a> {
    scoping: &'s Scoping,
    /// The scopes the visit is in, innermost last.
    scopes: Vec<ScopeId>,
    functions: Vec<BlockFunction>,
    /// The scopes of the functions that are the clause of an `if`.
    clauses: HashSet<ScopeId>,
    parameters: HashSet<SymbolId>,
    /// The bindings of `catch` parameters that are patterns.
    destructured: HashSet<SymbolId>,
    references: Vec<(ReferenceId, &'a str)>,
}

impl<'a> Visit<'a> for Found<'_, 'a> {
    fn enter_scope(&mut self, _: ScopeFlags, scope: &std::cell::Cell<Option<ScopeId>>) {
        self.scopes
            .push(scope.get().expect("the analysis numbers each scope"));
    }

    fn leave_scope(&mut self) {
        self.scopes.pop();
    }

    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        for clause in std::iter::once(&it.consequent).chain(&it.alternate) {
            if let Statement::FunctionDeclaration(function) = clause
                && let Some(scope) = function.scope_id.get()
            {
                self.clauses.insert(scope);
            }
        }
        walk::walk_if_statement(self, it);
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        let declared_in = *self
            .scopes
            .last()
            .expect("a function is inside the program");
        let declared_flags = self.scoping.scope_flags(declared_in);
        let scope = it.scope_id.get().expect("the analysis numbers each scope");
        let clause = self.clauses.contains(&scope);
        if it.is_declaration()
            && !it.r#async
            && !it.generator
            && (clause || !declared_flags.is_var())
            && !declared_flags.is_strict_mode()
            && let Some(symbol) = it.id.as_ref().and_then(|id| id.symbol_id.get())
        {
            self.functions.push(BlockFunction {
                symbol,
                scope,
                declared_in,
                clause,
            });
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_formal_parameters(&mut self, it: &FormalParameters<'a>) {
        for item in &it.items {
            let names = item.pattern.get_binding_identifiers();
            self.parameters
                .extend(names.iter().filter_map(|name| name.symbol_id.get()));
        }
        if let Some(rest) = &it.rest {
            let names = rest.rest.argument.get_binding_identifiers();
            self.parameters
                .extend(names.iter().filter_map(|name| name.symbol_id.get()));
        }
        walk::walk_formal_parameters(self, it);
    }

    fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
        if let Some(param) = &it.param
            && !matches!(param.pattern, BindingPattern::BindingIdentifier(_))
        {
            let names = param.pattern.get_binding_identifiers();
            self.destructured
                .extend(names.iter().filter_map(|name| name.symbol_id.get()));
        }
        walk::walk_catch_clause(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if let Some(reference) = it.reference_id.get() {
            self.references.push((reference, it.name.as_str()));
        }
    }
}
