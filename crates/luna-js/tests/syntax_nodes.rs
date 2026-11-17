//! The node table: every node of a tree with its parent and its kind, and the node of each
//! reference.

use luna_js::syntax::ast::GetSpan;
use luna_js::syntax::nodes::Nodes;
use luna_js::syntax::visit::AstKind;
use luna_js::syntax::{Arena, Context, Goal, Source, Unbounded, parse};

#[test]
fn every_node_has_its_parent_and_every_reference_its_node() {
    let text = "import d, { a as b } from 'm' with { type: 'json' };
        export default class C extends d { #p = 1; static { this.#p; } m([x, ...y] = [], { z = 2 } = {}) { return x?.[y](...z); } }
        label: for (const [k, v] of Object.entries({ a, [b]: `t${b}u`, get g() { return 1; } })) {
            switch (k) { case 'a': continue label; default: try { throw v; } catch ({ message }) { message; } }
        }
        export const f = async (p = 1) => { await p; ({ q: d.e } = { q: 1 }); };
        export { f as 'g' };";
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let parsed = parse(
        &arena,
        &source,
        Goal::Module,
        &Context::default(),
        &mut Unbounded,
    )
    .unwrap();
    let program = &parsed.program;
    let nodes = Nodes::build(&arena, &mut Unbounded, program, &parsed.analysis).unwrap();
    assert!(nodes.len() > 100, "{} nodes", nodes.len());
    let (root, first) = nodes.iter().next().unwrap();
    assert!(matches!(first, AstKind::Program(_)) && nodes.parent_id(root).is_none());
    for (id, kind) in nodes.iter().skip(1) {
        let parent = nodes
            .parent_id(id)
            .unwrap_or_else(|| panic!("{kind:?} has no parent"));
        let (outer, inner) = (nodes.kind(parent).span(), kind.span());
        assert!(
            outer.start <= inner.start && inner.end <= outer.end,
            "{kind:?} outside its parent"
        );
        let ancestors = nodes.ancestor_kinds(id).count();
        assert!(
            ancestors >= 1 && matches!(nodes.ancestor_kinds(id).last(), Some(AstKind::Program(_)))
        );
    }
    // Each reference's node is the identifier itself, inside its expression.
    let mut references = 0;
    for (reference_id, reference) in parsed.analysis.references() {
        if reference.removed {
            continue;
        }
        let node = nodes.reference_node(reference_id).unwrap();
        let AstKind::IdentifierReference(identifier) = nodes.kind(node) else {
            panic!("{:?}", nodes.kind(node));
        };
        assert_eq!(
            (identifier.name, identifier.span),
            (reference.name, reference.span)
        );
        references += 1;
    }
    // d, Object, a, b, b, k, v, message, x, y, z, p, d and f.
    assert_eq!(references, 14);
    // `message;` is an expression statement inside the catch clause.
    let message = nodes
        .iter()
        .find(|(_, kind)| matches!(kind, AstKind::IdentifierReference(it) if it.name == "message"))
        .unwrap()
        .0;
    let kinds: Vec<&str> = nodes
        .ancestor_kinds(message)
        .take(3)
        .map(|kind| format!("{kind:?}").split('(').next().unwrap().to_string())
        .map(|name| Box::leak(name.into_boxed_str()) as &str)
        .collect();
    assert_eq!(
        kinds,
        ["ExpressionStatement", "BlockStatement", "CatchClause"]
    );
}
