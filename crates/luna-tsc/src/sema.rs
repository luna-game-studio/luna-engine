//! A file read through `luna_js::syntax`: its tree, its analysis and its node table, with the
//! lookups the typer makes by symbol and by node that the analysis does not keep itself.

use std::collections::HashMap;

use luna_js::syntax::ast::{
    ArrowFunctionBody, ArrowFunctionExpression, BindingIdentifier, BindingPattern, Expression,
    Function, FunctionBody, GetSpan, Program, Span,
};
use luna_js::syntax::nodes::{NodeId, Nodes};
use luna_js::syntax::scope::{ReferenceId, ScopeFlags, ScopeId, SymbolFlags, SymbolId};
use luna_js::syntax::visit::AstKind;
use luna_js::syntax::{Analysis, Arena, Context, Error, Goal, Parsed, Source, Unbounded};

/// A node of the table: its id and kind.
#[derive(Clone, Copy)]
pub(crate) struct Node<'a> {
    id: NodeId,
    kind: AstKind<'a>,
}

impl<'a> Node<'a> {
    pub(crate) fn id(&self) -> NodeId {
        self.id
    }

    pub(crate) fn kind(&self) -> AstKind<'a> {
        self.kind
    }

    pub(crate) fn span(&self) -> Span {
        self.kind.span()
    }
}

/// A reference that resolves to a symbol, with its identifier's node.
#[derive(Clone, Copy)]
pub(crate) struct Ref {
    node: NodeId,
    write: bool,
}

impl Ref {
    pub(crate) fn node_id(&self) -> NodeId {
        self.node
    }

    pub(crate) fn is_write(&self) -> bool {
        self.write
    }
}

/// A parsed module file.
pub(crate) struct Semantic<'a> {
    program: &'a Program<'a>,
    analysis: &'a Analysis<'a>,
    /// The program's node.
    root: NodeId,
    nodes: Nodes<'a>,
    /// Each symbol's declarations: the declarator, function, parameter, `catch` parameter,
    /// class or import specifier that binds it, in source order.
    declarations: HashMap<SymbolId, Vec<NodeId>>,
    /// Each symbol's references, in source order.
    references: HashMap<SymbolId, Vec<Ref>>,
    /// The function or arrow node of each function scope.
    scopes: HashMap<ScopeId, NodeId>,
}

/// Whether `kind` binds the names in it.
fn declares(kind: AstKind) -> bool {
    matches!(
        kind,
        AstKind::VariableDeclarator(_)
            | AstKind::Function(_)
            | AstKind::FormalParameter(_)
            | AstKind::FormalParameterRest(_)
            | AstKind::CatchParameter(_)
            | AstKind::Class(_)
            | AstKind::ImportSpecifier(_)
            | AstKind::ImportDefaultSpecifier(_)
            | AstKind::ImportNamespaceSpecifier(_)
    )
}

/// Parses module `source`, file `path`, into `arena`; a syntax error names its position.
pub(crate) fn parse<'a>(
    arena: &'a Arena,
    source: &'a Source<'a>,
    path: &str,
) -> Result<Parsed<'a>, String> {
    let parsed = luna_js::syntax::parse(
        arena,
        source,
        Goal::Module,
        &Context::default(),
        &mut Unbounded,
    );
    parsed.map_err(|e| match e {
        Error::Syntax(e) => {
            let at = source.position(e.span.start);
            format!("{path}:{}:{}: {}", at.line, at.column, e.message)
        }
        Error::Exhausted(_) => format!("{path}: nests too deep to read"),
    })
}

/// The source of `text`, file `path`.
pub(crate) fn source<'t>(path: &str, text: &'t str) -> Result<Source<'t>, String> {
    Source::new(text).map_err(|_| format!("{path}: too long to read"))
}

impl<'a> Semantic<'a> {
    /// The semantics of `parsed`, file `path`, with its node table in `arena`.
    pub(crate) fn new(
        arena: &'a Arena,
        parsed: &'a Parsed<'a>,
        path: &str,
    ) -> Result<Self, String> {
        let (program, analysis) = (&parsed.program, &parsed.analysis);
        let nodes = Nodes::build(arena, &mut Unbounded, program, analysis)
            .map_err(|_| format!("{path}: nests too deep to read"))?;
        let mut declarations: HashMap<SymbolId, Vec<NodeId>> = HashMap::new();
        let mut scopes = HashMap::new();
        let mut root = None;
        for (id, kind) in nodes.iter() {
            root.get_or_insert(id);
            match kind {
                AstKind::BindingIdentifier(b) => {
                    let Some(symbol) = b.symbol_id.get() else {
                        continue;
                    };
                    let mut up =
                        std::iter::successors(nodes.parent_id(id), |p| nodes.parent_id(*p));
                    if let Some(at) = up.find(|p| declares(nodes.kind(*p))) {
                        declarations.entry(symbol).or_default().push(at);
                    }
                }
                AstKind::Function(f) => {
                    scopes.insert(f.scope_id(), id);
                }
                AstKind::ArrowFunctionExpression(f) => {
                    scopes.insert(f.scope_id(), id);
                }
                _ => {}
            }
        }
        let mut references: HashMap<SymbolId, Vec<Ref>> = HashMap::new();
        for (r, reference) in analysis.references() {
            if reference.removed {
                continue;
            }
            if let (Some(symbol), Some(node)) = (reference.symbol, nodes.reference_node(r)) {
                let write = reference.is_write();
                references
                    .entry(symbol)
                    .or_default()
                    .push(Ref { node, write });
            }
        }
        Ok(Semantic {
            program,
            analysis,
            root: root.ok_or_else(|| format!("{path}: no program"))?,
            nodes,
            declarations,
            references,
            scopes,
        })
    }

    pub(crate) fn program(&self) -> &'a Program<'a> {
        self.program
    }

    pub(crate) fn nodes(&self) -> AstNodes<'_, 'a> {
        AstNodes(&self.nodes, self.program)
    }

    pub(crate) fn scoping(&self) -> Scoping<'_, 'a> {
        Scoping(self)
    }

    /// The node that declares `symbol` first.
    pub(crate) fn symbol_declaration(&self, symbol: SymbolId) -> Node<'a> {
        self.nodes()
            .get_node(self.scoping().symbol_declaration(symbol))
    }
}

/// The node table, as the typer walks it.
#[derive(Clone, Copy)]
pub(crate) struct AstNodes<'s, 'a>(&'s Nodes<'a>, &'a Program<'a>);

impl<'s, 'a> AstNodes<'s, 'a> {
    pub(crate) fn program(&self) -> &'a Program<'a> {
        self.1
    }

    pub(crate) fn get_node(&self, id: NodeId) -> Node<'a> {
        Node {
            id,
            kind: self.0.kind(id),
        }
    }

    pub(crate) fn kind(&self, id: NodeId) -> AstKind<'a> {
        self.0.kind(id)
    }

    /// The node around `id`; the program itself for the program.
    pub(crate) fn parent_id(&self, id: NodeId) -> NodeId {
        self.0.parent_id(id).unwrap_or(id)
    }

    /// The kind of the node around `id`; the program's own for the program.
    pub(crate) fn parent_kind(&self, id: NodeId) -> AstKind<'a> {
        self.0.parent_kind(id).unwrap_or_else(|| self.0.kind(id))
    }

    /// The kinds of the nodes around `id`, innermost first.
    pub(crate) fn ancestor_kinds(&self, id: NodeId) -> impl Iterator<Item = AstKind<'a>> + 's {
        self.0.ancestor_kinds(id)
    }

    /// The nodes around `id`, innermost first.
    pub(crate) fn ancestors(&self, id: NodeId) -> impl Iterator<Item = Node<'a>> + 's {
        let nodes = *self;
        std::iter::successors(self.0.parent_id(id), move |p| nodes.0.parent_id(*p))
            .map(move |p| nodes.get_node(p))
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Node<'a>> + 's {
        self.0.iter().map(|(id, kind)| Node { id, kind })
    }
}

/// Scopes, symbols and references, as the typer asks for them.
#[derive(Clone, Copy)]
pub(crate) struct Scoping<'s, 'a>(&'s Semantic<'a>);

impl<'s, 'a> Scoping<'s, 'a> {
    pub(crate) fn get_reference(
        &self,
        r: ReferenceId,
    ) -> &'a luna_js::syntax::scope::Reference<'a> {
        self.0.analysis.get_reference(r)
    }

    /// The references that resolve to `symbol`.
    pub(crate) fn get_resolved_references(
        &self,
        symbol: SymbolId,
    ) -> impl Iterator<Item = Ref> + 's {
        let refs = self.0.references.get(&symbol);
        refs.into_iter().flatten().copied()
    }

    /// The node that declares `symbol` first.
    pub(crate) fn symbol_declaration(&self, symbol: SymbolId) -> NodeId {
        let all = self.0.declarations.get(&symbol);
        all.and_then(|d| d.first().copied()).unwrap_or(self.0.root)
    }

    /// Whether `symbol` is declared more than once (`var x; var x;`).
    pub(crate) fn redeclared(&self, symbol: SymbolId) -> bool {
        self.0
            .declarations
            .get(&symbol)
            .is_some_and(|d| d.len() > 1)
    }

    pub(crate) fn symbol_ids(&self) -> impl Iterator<Item = SymbolId> + 's {
        (0..self.0.analysis.symbols_len()).map(SymbolId::new)
    }

    pub(crate) fn symbol_name(&self, symbol: SymbolId) -> &'a str {
        self.0.analysis.symbol_name(symbol)
    }

    pub(crate) fn symbol_flags(&self, symbol: SymbolId) -> SymbolFlags {
        self.0.analysis.symbol_flags(symbol)
    }

    pub(crate) fn symbol_scope_id(&self, symbol: SymbolId) -> ScopeId {
        self.0.analysis.symbol_scope_id(symbol)
    }

    pub(crate) fn symbol_span(&self, symbol: SymbolId) -> Span {
        self.0.analysis.symbol_span(symbol)
    }

    pub(crate) fn root_scope_id(&self) -> ScopeId {
        self.0.analysis.root_scope_id()
    }

    pub(crate) fn scope_parent_id(&self, scope: ScopeId) -> Option<ScopeId> {
        self.0.analysis.scope_parent_id(scope)
    }

    pub(crate) fn scope_flags(&self, scope: ScopeId) -> ScopeFlags {
        self.0.analysis.scope_flags(scope)
    }

    /// `scope` and the scopes around it, innermost first.
    pub(crate) fn scope_ancestors(&self, scope: ScopeId) -> impl Iterator<Item = ScopeId> + 's {
        self.0.analysis.ancestors(scope)
    }

    /// The binding of `name` in `scope` itself.
    pub(crate) fn get_binding(&self, scope: ScopeId, name: &str) -> Option<SymbolId> {
        self.0.analysis.get_binding(scope, name)
    }

    /// The binding `name` resolves to in `scope`.
    pub(crate) fn find_binding(&self, scope: ScopeId, name: &str) -> Option<SymbolId> {
        let mut around = self.0.analysis.ancestors(scope);
        around.find_map(|s| self.0.analysis.get_binding(s, name))
    }

    /// The function or arrow node of function scope `scope`.
    pub(crate) fn function_node(&self, scope: ScopeId) -> Option<NodeId> {
        self.0.scopes.get(&scope).copied()
    }
}

/// A string literal's value, when it has no lone surrogate.
pub(crate) trait StrValue<'a> {
    fn value_str(&self) -> Option<std::borrow::Cow<'a, str>>;
}

impl<'a> StrValue<'a> for luna_js::syntax::ast::StringLiteral<'a> {
    fn value_str(&self) -> Option<std::borrow::Cow<'a, str>> {
        match self.value() {
            luna_js::syntax::Cooked::Utf8(text) => Some(text),
            luna_js::syntax::Cooked::Units(_) => None,
        }
    }
}

/// What the typer asks of the tree beyond its fields.
pub(crate) trait SpanExt {
    /// Whether `other` lies within this span, its ends included.
    fn contains_inclusive(&self, other: Span) -> bool;
}

impl SpanExt for Span {
    fn contains_inclusive(&self, other: Span) -> bool {
        self.start <= other.start && other.end <= self.end
    }
}

pub(crate) trait PatternExt<'a> {
    /// The name the pattern is, when it is one.
    fn get_binding_identifier(&self) -> Option<&BindingIdentifier<'a>>;
}

impl<'a> PatternExt<'a> for BindingPattern<'a> {
    fn get_binding_identifier(&self) -> Option<&BindingIdentifier<'a>> {
        match self {
            BindingPattern::BindingIdentifier(id) => Some(id),
            _ => None,
        }
    }
}

pub(crate) trait FunctionExt {
    /// Whether the function is a declaration, not an expression.
    fn is_declaration(&self) -> bool;
}

impl FunctionExt for Function<'_> {
    fn is_declaration(&self) -> bool {
        !self.is_expression()
    }
}

pub(crate) trait ArrowExt<'a> {
    /// The expression an arrow with an expression body returns.
    fn get_expression(&self) -> Option<&Expression<'a>>;
    /// The body of an arrow with a block body.
    fn get_function_body(&self) -> Option<&FunctionBody<'a>>;
}

impl<'a> ArrowExt<'a> for ArrowFunctionExpression<'a> {
    fn get_expression(&self) -> Option<&Expression<'a>> {
        self.body.as_expression()
    }

    fn get_function_body(&self) -> Option<&FunctionBody<'a>> {
        match &self.body {
            ArrowFunctionBody::FunctionBody(body) => Some(body),
            ArrowFunctionBody::Expression(_) => None,
        }
    }
}
