//! The node table, on request: every node of a tree with its parent and its kind, and the
//! node of each reference, for the tools that walk upwards from a node.

use super::Analysis;
use super::arena::{Arena, Budget, Exhausted, Vec};
use super::ast::Program;
use super::scope::ReferenceId;
use super::visit::{AstKind, Visit};

/// A node's place in the table; the program is the first.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Every node of a tree in the order a walk enters them, each with its parent.
#[derive(Debug)]
pub struct Nodes<'a> {
    kinds: Vec<'a, AstKind<'a>>,
    parents: Vec<'a, Option<NodeId>>,
    /// The node of each reference, by its id.
    references: Vec<'a, Option<NodeId>>,
}

impl<'a> Nodes<'a> {
    /// The table of `program`, whose analysis is `analysis`, in `arena`.
    pub fn build(
        arena: &'a Arena,
        budget: &mut dyn Budget,
        program: &'a Program<'a>,
        analysis: &Analysis<'a>,
    ) -> Result<Nodes<'a>, Exhausted> {
        let mut references = arena.vec();
        arena.reserve(budget, &mut references, analysis.references_len())?;
        references.resize(analysis.references_len(), None);
        let mut builder = Builder {
            arena,
            budget,
            nodes: Nodes {
                kinds: arena.vec(),
                parents: arena.vec(),
                references,
            },
            open: arena.vec(),
            exhausted: None,
        };
        builder.visit_program(program);
        match builder.exhausted {
            Some(why) => Err(why),
            None => Ok(builder.nodes),
        }
    }

    pub fn len(&self) -> usize {
        self.kinds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    pub fn kind(&self, node: NodeId) -> AstKind<'a> {
        self.kinds[node.index()]
    }

    pub fn parent_id(&self, node: NodeId) -> Option<NodeId> {
        self.parents[node.index()]
    }

    pub fn parent_kind(&self, node: NodeId) -> Option<AstKind<'a>> {
        self.parent_id(node).map(|parent| self.kind(parent))
    }

    /// The kinds of the nodes around `node`, innermost first.
    pub fn ancestor_kinds(&self, node: NodeId) -> impl Iterator<Item = AstKind<'a>> + '_ {
        std::iter::successors(self.parent_id(node), |parent| self.parent_id(*parent))
            .map(|parent| self.kind(parent))
    }

    /// Every node with its kind, in the order a walk enters them.
    pub fn iter(&self) -> impl Iterator<Item = (NodeId, AstKind<'a>)> + '_ {
        let ids = (0..self.kinds.len()).map(|index| NodeId(index as u32));
        ids.zip(self.kinds.iter().copied())
    }

    /// The identifier node of `reference`.
    pub fn reference_node(&self, reference: ReferenceId) -> Option<NodeId> {
        self.references.get(reference.index()).copied().flatten()
    }
}

struct Builder<'a, 'b> {
    arena: &'a Arena,
    budget: &'b mut dyn Budget,
    nodes: Nodes<'a>,
    /// The nodes entered and not yet left, innermost last.
    open: Vec<'a, NodeId>,
    exhausted: Option<Exhausted>,
}

impl<'a> Visit<'a> for Builder<'a, '_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        if self.exhausted.is_some() {
            return;
        }
        let id = NodeId(self.nodes.kinds.len() as u32);
        let parent = self.open.last().copied();
        let pushed = self
            .arena
            .push(self.budget, &mut self.nodes.kinds, kind)
            .and_then(|()| {
                self.arena
                    .push(self.budget, &mut self.nodes.parents, parent)
            })
            .and_then(|()| self.arena.push(self.budget, &mut self.open, id));
        if let Err(why) = pushed {
            self.exhausted = Some(why);
            // The walk goes on; what it enters from here is not recorded.
            self.nodes.kinds.truncate(id.index());
            self.nodes.parents.truncate(id.index());
            return;
        }
        if let AstKind::IdentifierReference(identifier) = kind
            && let Some(reference) = identifier.reference_id.get()
            && let Some(slot) = self.nodes.references.get_mut(reference.index())
        {
            *slot = Some(id);
        }
    }

    fn leave_node(&mut self, _: AstKind<'a>) {
        if self.exhausted.is_none() {
            self.open.pop();
        }
    }
}
