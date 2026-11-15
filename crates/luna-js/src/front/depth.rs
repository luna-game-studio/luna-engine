//! The bound on the tree's depth. oxc's checks and the compiler walk the tree recursively,
//! so a program is refused before either runs when a path from its root passes more than
//! [`MAX_DEPTH`] units: a unit per expression, statement and pattern on the path, and
//! [`FUNCTION_UNITS`] more per function and class, whose walks take the most stack.

use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentTarget, BindingPattern, Class, Expression, Function,
    Program, Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

use super::SyntaxError;

/// How many units deep the tree may be.
pub const MAX_DEPTH: u32 = 1024;

/// The units a function or a class adds to the expression or statement it is.
pub const FUNCTION_UNITS: u32 = 3;

/// Fails at the first node of `program` past [`MAX_DEPTH`].
pub(super) fn check(program: &Program<'_>) -> Result<(), SyntaxError> {
    let mut depth = Depth {
        depth: 0,
        too_deep: None,
    };
    depth.visit_program(program);
    match depth.too_deep {
        Some(at) => Err(SyntaxError::new("the source is nested too deeply", at)),
        None => Ok(()),
    }
}

struct Depth {
    depth: u32,
    /// Where the walk first went too deep; it goes no deeper from then on.
    too_deep: Option<u32>,
}

impl Depth {
    /// Walks into a node of `units` at `span` with `walk`, unless that is too deep.
    fn enter(&mut self, units: u32, span: Span, walk: impl FnOnce(&mut Depth)) {
        if self.too_deep.is_some() {
            return;
        }
        if self.depth + units > MAX_DEPTH {
            self.too_deep = Some(span.start);
            return;
        }
        self.depth += units;
        walk(self);
        self.depth -= units;
    }
}

impl<'a> Visit<'a> for Depth {
    fn visit_expression(&mut self, it: &Expression<'a>) {
        self.enter(1, it.span(), |depth| walk::walk_expression(depth, it));
    }

    fn visit_statement(&mut self, it: &Statement<'a>) {
        self.enter(1, it.span(), |depth| walk::walk_statement(depth, it));
    }

    fn visit_binding_pattern(&mut self, it: &BindingPattern<'a>) {
        self.enter(1, it.span(), |depth| walk::walk_binding_pattern(depth, it));
    }

    fn visit_assignment_target(&mut self, it: &AssignmentTarget<'a>) {
        self.enter(1, it.span(), |depth| {
            walk::walk_assignment_target(depth, it);
        });
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        self.enter(FUNCTION_UNITS, it.span, |depth| {
            walk::walk_function(depth, it, flags);
        });
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.enter(FUNCTION_UNITS, it.span, |depth| {
            walk::walk_arrow_function_expression(depth, it);
        });
    }

    fn visit_class(&mut self, it: &Class<'a>) {
        self.enter(FUNCTION_UNITS, it.span, |depth| walk::walk_class(depth, it));
    }
}
