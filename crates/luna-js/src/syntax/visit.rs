//! A read-only walk of the tree, as oxc's `Visit` is: a method a node type, each walking
//! the node's children in source order by default, and `enter_node` and `leave_node` around
//! every node, with its [`AstKind`].

use super::ast::*;

/// A node of the tree, by reference.
#[derive(Clone, Copy, Debug)]
pub enum AstKind<'a> {
    Program(&'a Program<'a>),
    Hashbang(&'a Hashbang<'a>),
    Directive(&'a Directive<'a>),
    BooleanLiteral(&'a BooleanLiteral),
    NullLiteral(&'a NullLiteral),
    NumericLiteral(&'a NumericLiteral<'a>),
    BigIntLiteral(&'a BigIntLiteral<'a>),
    StringLiteral(&'a StringLiteral<'a>),
    RegExpLiteral(&'a RegExpLiteral<'a>),
    TemplateLiteral(&'a TemplateLiteral<'a>),
    TemplateElement(&'a TemplateElement<'a>),
    IdentifierName(&'a IdentifierName<'a>),
    IdentifierReference(&'a IdentifierReference<'a>),
    BindingIdentifier(&'a BindingIdentifier<'a>),
    LabelIdentifier(&'a LabelIdentifier<'a>),
    PrivateIdentifier(&'a PrivateIdentifier<'a>),
    Super(&'a Super),
    ThisExpression(&'a ThisExpression),
    ImportMeta(&'a ImportMeta),
    NewTarget(&'a NewTarget),
    Elision(&'a Elision),
    ArrayExpression(&'a ArrayExpression<'a>),
    ObjectExpression(&'a ObjectExpression<'a>),
    ObjectProperty(&'a ObjectProperty<'a>),
    TaggedTemplateExpression(&'a TaggedTemplateExpression<'a>),
    ComputedMemberExpression(&'a ComputedMemberExpression<'a>),
    StaticMemberExpression(&'a StaticMemberExpression<'a>),
    PrivateFieldExpression(&'a PrivateFieldExpression<'a>),
    CallExpression(&'a CallExpression<'a>),
    NewExpression(&'a NewExpression<'a>),
    SpreadElement(&'a SpreadElement<'a>),
    UpdateExpression(&'a UpdateExpression<'a>),
    UnaryExpression(&'a UnaryExpression<'a>),
    BinaryExpression(&'a BinaryExpression<'a>),
    PrivateInExpression(&'a PrivateInExpression<'a>),
    LogicalExpression(&'a LogicalExpression<'a>),
    ConditionalExpression(&'a ConditionalExpression<'a>),
    AssignmentExpression(&'a AssignmentExpression<'a>),
    ArrayAssignmentTarget(&'a ArrayAssignmentTarget<'a>),
    ObjectAssignmentTarget(&'a ObjectAssignmentTarget<'a>),
    AssignmentTargetRest(&'a AssignmentTargetRest<'a>),
    AssignmentTargetWithDefault(&'a AssignmentTargetWithDefault<'a>),
    AssignmentTargetPropertyIdentifier(&'a AssignmentTargetPropertyIdentifier<'a>),
    AssignmentTargetPropertyProperty(&'a AssignmentTargetPropertyProperty<'a>),
    SequenceExpression(&'a SequenceExpression<'a>),
    AwaitExpression(&'a AwaitExpression<'a>),
    ChainExpression(&'a ChainExpression<'a>),
    ParenthesizedExpression(&'a ParenthesizedExpression<'a>),
    YieldExpression(&'a YieldExpression<'a>),
    ImportExpression(&'a ImportExpression<'a>),
    BlockStatement(&'a BlockStatement<'a>),
    VariableDeclaration(&'a VariableDeclaration<'a>),
    VariableDeclarator(&'a VariableDeclarator<'a>),
    EmptyStatement(&'a EmptyStatement),
    DebuggerStatement(&'a DebuggerStatement),
    ExpressionStatement(&'a ExpressionStatement<'a>),
    IfStatement(&'a IfStatement<'a>),
    DoWhileStatement(&'a DoWhileStatement<'a>),
    WhileStatement(&'a WhileStatement<'a>),
    ForStatement(&'a ForStatement<'a>),
    ForInStatement(&'a ForInStatement<'a>),
    ForOfStatement(&'a ForOfStatement<'a>),
    ContinueStatement(&'a ContinueStatement<'a>),
    BreakStatement(&'a BreakStatement<'a>),
    ReturnStatement(&'a ReturnStatement<'a>),
    WithStatement(&'a WithStatement<'a>),
    SwitchStatement(&'a SwitchStatement<'a>),
    SwitchCase(&'a SwitchCase<'a>),
    LabeledStatement(&'a LabeledStatement<'a>),
    ThrowStatement(&'a ThrowStatement<'a>),
    TryStatement(&'a TryStatement<'a>),
    CatchClause(&'a CatchClause<'a>),
    CatchParameter(&'a CatchParameter<'a>),
    AssignmentPattern(&'a AssignmentPattern<'a>),
    ObjectPattern(&'a ObjectPattern<'a>),
    BindingProperty(&'a BindingProperty<'a>),
    ArrayPattern(&'a ArrayPattern<'a>),
    BindingRestElement(&'a BindingRestElement<'a>),
    Function(&'a Function<'a>),
    FormalParameters(&'a FormalParameters<'a>),
    FormalParameter(&'a FormalParameter<'a>),
    FormalParameterRest(&'a FormalParameterRest<'a>),
    FunctionBody(&'a FunctionBody<'a>),
    ArrowFunctionExpression(&'a ArrowFunctionExpression<'a>),
    Class(&'a Class<'a>),
    ClassHeritage(&'a ClassHeritage<'a>),
    ClassBody(&'a ClassBody<'a>),
    MethodDefinition(&'a MethodDefinition<'a>),
    PropertyDefinition(&'a PropertyDefinition<'a>),
    StaticBlock(&'a StaticBlock<'a>),
    ImportDeclaration(&'a ImportDeclaration<'a>),
    ImportSpecifier(&'a ImportSpecifier<'a>),
    ImportDefaultSpecifier(&'a ImportDefaultSpecifier<'a>),
    ImportNamespaceSpecifier(&'a ImportNamespaceSpecifier<'a>),
    WithClause(&'a WithClause<'a>),
    ImportAttribute(&'a ImportAttribute<'a>),
    ExportDeclaration(&'a ExportDeclaration<'a>),
    ExportNamedDeclaration(&'a ExportNamedDeclaration<'a>),
    ExportFromDeclaration(&'a ExportFromDeclaration<'a>),
    ExportDefaultDeclaration(&'a ExportDefaultDeclaration<'a>),
    ExportAllDeclaration(&'a ExportAllDeclaration<'a>),
    ExportSpecifier(&'a ExportSpecifier<'a>),
}

impl GetSpan for AstKind<'_> {
    fn span(&self) -> Span {
        match self {
            AstKind::Program(it) => it.span,
            AstKind::Hashbang(it) => it.span,
            AstKind::Directive(it) => it.span,
            AstKind::BooleanLiteral(it) => it.span,
            AstKind::NullLiteral(it) => it.span,
            AstKind::NumericLiteral(it) => it.span,
            AstKind::BigIntLiteral(it) => it.span,
            AstKind::StringLiteral(it) => it.span,
            AstKind::RegExpLiteral(it) => it.span,
            AstKind::TemplateLiteral(it) => it.span,
            AstKind::TemplateElement(it) => it.span,
            AstKind::IdentifierName(it) => it.span,
            AstKind::IdentifierReference(it) => it.span,
            AstKind::BindingIdentifier(it) => it.span,
            AstKind::LabelIdentifier(it) => it.span,
            AstKind::PrivateIdentifier(it) => it.span,
            AstKind::Super(it) => it.span,
            AstKind::ThisExpression(it) => it.span,
            AstKind::ImportMeta(it) => it.span,
            AstKind::NewTarget(it) => it.span,
            AstKind::Elision(it) => it.span,
            AstKind::ArrayExpression(it) => it.span,
            AstKind::ObjectExpression(it) => it.span,
            AstKind::ObjectProperty(it) => it.span,
            AstKind::TaggedTemplateExpression(it) => it.span,
            AstKind::ComputedMemberExpression(it) => it.span,
            AstKind::StaticMemberExpression(it) => it.span,
            AstKind::PrivateFieldExpression(it) => it.span,
            AstKind::CallExpression(it) => it.span,
            AstKind::NewExpression(it) => it.span,
            AstKind::SpreadElement(it) => it.span,
            AstKind::UpdateExpression(it) => it.span,
            AstKind::UnaryExpression(it) => it.span,
            AstKind::BinaryExpression(it) => it.span,
            AstKind::PrivateInExpression(it) => it.span,
            AstKind::LogicalExpression(it) => it.span,
            AstKind::ConditionalExpression(it) => it.span,
            AstKind::AssignmentExpression(it) => it.span,
            AstKind::ArrayAssignmentTarget(it) => it.span,
            AstKind::ObjectAssignmentTarget(it) => it.span,
            AstKind::AssignmentTargetRest(it) => it.span,
            AstKind::AssignmentTargetWithDefault(it) => it.span,
            AstKind::AssignmentTargetPropertyIdentifier(it) => it.span,
            AstKind::AssignmentTargetPropertyProperty(it) => it.span,
            AstKind::SequenceExpression(it) => it.span,
            AstKind::AwaitExpression(it) => it.span,
            AstKind::ChainExpression(it) => it.span,
            AstKind::ParenthesizedExpression(it) => it.span,
            AstKind::YieldExpression(it) => it.span,
            AstKind::ImportExpression(it) => it.span,
            AstKind::BlockStatement(it) => it.span,
            AstKind::VariableDeclaration(it) => it.span,
            AstKind::VariableDeclarator(it) => it.span,
            AstKind::EmptyStatement(it) => it.span,
            AstKind::DebuggerStatement(it) => it.span,
            AstKind::ExpressionStatement(it) => it.span,
            AstKind::IfStatement(it) => it.span,
            AstKind::DoWhileStatement(it) => it.span,
            AstKind::WhileStatement(it) => it.span,
            AstKind::ForStatement(it) => it.span,
            AstKind::ForInStatement(it) => it.span,
            AstKind::ForOfStatement(it) => it.span,
            AstKind::ContinueStatement(it) => it.span,
            AstKind::BreakStatement(it) => it.span,
            AstKind::ReturnStatement(it) => it.span,
            AstKind::WithStatement(it) => it.span,
            AstKind::SwitchStatement(it) => it.span,
            AstKind::SwitchCase(it) => it.span,
            AstKind::LabeledStatement(it) => it.span,
            AstKind::ThrowStatement(it) => it.span,
            AstKind::TryStatement(it) => it.span,
            AstKind::CatchClause(it) => it.span,
            AstKind::CatchParameter(it) => it.span,
            AstKind::AssignmentPattern(it) => it.span,
            AstKind::ObjectPattern(it) => it.span,
            AstKind::BindingProperty(it) => it.span,
            AstKind::ArrayPattern(it) => it.span,
            AstKind::BindingRestElement(it) => it.span,
            AstKind::Function(it) => it.span,
            AstKind::FormalParameters(it) => it.span,
            AstKind::FormalParameter(it) => it.span,
            AstKind::FormalParameterRest(it) => it.span,
            AstKind::FunctionBody(it) => it.span,
            AstKind::ArrowFunctionExpression(it) => it.span,
            AstKind::Class(it) => it.span,
            AstKind::ClassHeritage(it) => it.expression.span(),
            AstKind::ClassBody(it) => it.span,
            AstKind::MethodDefinition(it) => it.span,
            AstKind::PropertyDefinition(it) => it.span,
            AstKind::StaticBlock(it) => it.span,
            AstKind::ImportDeclaration(it) => it.span,
            AstKind::ImportSpecifier(it) => it.span,
            AstKind::ImportDefaultSpecifier(it) => it.span,
            AstKind::ImportNamespaceSpecifier(it) => it.span,
            AstKind::WithClause(it) => it.span,
            AstKind::ImportAttribute(it) => it.span,
            AstKind::ExportDeclaration(it) => it.span,
            AstKind::ExportNamedDeclaration(it) => it.span,
            AstKind::ExportFromDeclaration(it) => it.span,
            AstKind::ExportDefaultDeclaration(it) => it.span,
            AstKind::ExportAllDeclaration(it) => it.span,
            AstKind::ExportSpecifier(it) => it.span,
        }
    }
}

/// A walk of the tree: override a node type's method to see those nodes, and call its
/// `walk` function to go on into their children.
pub trait Visit<'a>: Sized {
    /// Called before a node's children are walked.
    fn enter_node(&mut self, _: AstKind<'a>) {}

    /// Called after a node's children are walked.
    fn leave_node(&mut self, _: AstKind<'a>) {}

    fn visit_program(&mut self, it: &'a Program<'a>) {
        walk::walk_program(self, it);
    }

    fn visit_hashbang(&mut self, it: &'a Hashbang<'a>) {
        walk::walk_hashbang(self, it);
    }

    fn visit_directive(&mut self, it: &'a Directive<'a>) {
        walk::walk_directive(self, it);
    }

    fn visit_boolean_literal(&mut self, it: &'a BooleanLiteral) {
        walk::walk_boolean_literal(self, it);
    }

    fn visit_null_literal(&mut self, it: &'a NullLiteral) {
        walk::walk_null_literal(self, it);
    }

    fn visit_numeric_literal(&mut self, it: &'a NumericLiteral<'a>) {
        walk::walk_numeric_literal(self, it);
    }

    fn visit_big_int_literal(&mut self, it: &'a BigIntLiteral<'a>) {
        walk::walk_big_int_literal(self, it);
    }

    fn visit_string_literal(&mut self, it: &'a StringLiteral<'a>) {
        walk::walk_string_literal(self, it);
    }

    fn visit_reg_exp_literal(&mut self, it: &'a RegExpLiteral<'a>) {
        walk::walk_reg_exp_literal(self, it);
    }

    fn visit_template_literal(&mut self, it: &'a TemplateLiteral<'a>) {
        walk::walk_template_literal(self, it);
    }

    fn visit_template_element(&mut self, it: &'a TemplateElement<'a>) {
        walk::walk_template_element(self, it);
    }

    fn visit_identifier_name(&mut self, it: &'a IdentifierName<'a>) {
        walk::walk_identifier_name(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &'a IdentifierReference<'a>) {
        walk::walk_identifier_reference(self, it);
    }

    fn visit_binding_identifier(&mut self, it: &'a BindingIdentifier<'a>) {
        walk::walk_binding_identifier(self, it);
    }

    fn visit_label_identifier(&mut self, it: &'a LabelIdentifier<'a>) {
        walk::walk_label_identifier(self, it);
    }

    fn visit_private_identifier(&mut self, it: &'a PrivateIdentifier<'a>) {
        walk::walk_private_identifier(self, it);
    }

    fn visit_super(&mut self, it: &'a Super) {
        walk::walk_super(self, it);
    }

    fn visit_this_expression(&mut self, it: &'a ThisExpression) {
        walk::walk_this_expression(self, it);
    }

    fn visit_import_meta(&mut self, it: &'a ImportMeta) {
        walk::walk_import_meta(self, it);
    }

    fn visit_new_target(&mut self, it: &'a NewTarget) {
        walk::walk_new_target(self, it);
    }

    fn visit_elision(&mut self, it: &'a Elision) {
        walk::walk_elision(self, it);
    }

    fn visit_array_expression(&mut self, it: &'a ArrayExpression<'a>) {
        walk::walk_array_expression(self, it);
    }

    fn visit_object_expression(&mut self, it: &'a ObjectExpression<'a>) {
        walk::walk_object_expression(self, it);
    }

    fn visit_object_property(&mut self, it: &'a ObjectProperty<'a>) {
        walk::walk_object_property(self, it);
    }

    fn visit_tagged_template_expression(&mut self, it: &'a TaggedTemplateExpression<'a>) {
        walk::walk_tagged_template_expression(self, it);
    }

    fn visit_computed_member_expression(&mut self, it: &'a ComputedMemberExpression<'a>) {
        walk::walk_computed_member_expression(self, it);
    }

    fn visit_static_member_expression(&mut self, it: &'a StaticMemberExpression<'a>) {
        walk::walk_static_member_expression(self, it);
    }

    fn visit_private_field_expression(&mut self, it: &'a PrivateFieldExpression<'a>) {
        walk::walk_private_field_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &'a CallExpression<'a>) {
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &'a NewExpression<'a>) {
        walk::walk_new_expression(self, it);
    }

    fn visit_spread_element(&mut self, it: &'a SpreadElement<'a>) {
        walk::walk_spread_element(self, it);
    }

    fn visit_update_expression(&mut self, it: &'a UpdateExpression<'a>) {
        walk::walk_update_expression(self, it);
    }

    fn visit_unary_expression(&mut self, it: &'a UnaryExpression<'a>) {
        walk::walk_unary_expression(self, it);
    }

    fn visit_binary_expression(&mut self, it: &'a BinaryExpression<'a>) {
        walk::walk_binary_expression(self, it);
    }

    fn visit_private_in_expression(&mut self, it: &'a PrivateInExpression<'a>) {
        walk::walk_private_in_expression(self, it);
    }

    fn visit_logical_expression(&mut self, it: &'a LogicalExpression<'a>) {
        walk::walk_logical_expression(self, it);
    }

    fn visit_conditional_expression(&mut self, it: &'a ConditionalExpression<'a>) {
        walk::walk_conditional_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &'a AssignmentExpression<'a>) {
        walk::walk_assignment_expression(self, it);
    }

    fn visit_array_assignment_target(&mut self, it: &'a ArrayAssignmentTarget<'a>) {
        walk::walk_array_assignment_target(self, it);
    }

    fn visit_object_assignment_target(&mut self, it: &'a ObjectAssignmentTarget<'a>) {
        walk::walk_object_assignment_target(self, it);
    }

    fn visit_assignment_target_rest(&mut self, it: &'a AssignmentTargetRest<'a>) {
        walk::walk_assignment_target_rest(self, it);
    }

    fn visit_assignment_target_with_default(&mut self, it: &'a AssignmentTargetWithDefault<'a>) {
        walk::walk_assignment_target_with_default(self, it);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        it: &'a AssignmentTargetPropertyIdentifier<'a>,
    ) {
        walk::walk_assignment_target_property_identifier(self, it);
    }

    fn visit_assignment_target_property_property(
        &mut self,
        it: &'a AssignmentTargetPropertyProperty<'a>,
    ) {
        walk::walk_assignment_target_property_property(self, it);
    }

    fn visit_sequence_expression(&mut self, it: &'a SequenceExpression<'a>) {
        walk::walk_sequence_expression(self, it);
    }

    fn visit_await_expression(&mut self, it: &'a AwaitExpression<'a>) {
        walk::walk_await_expression(self, it);
    }

    fn visit_chain_expression(&mut self, it: &'a ChainExpression<'a>) {
        walk::walk_chain_expression(self, it);
    }

    fn visit_parenthesized_expression(&mut self, it: &'a ParenthesizedExpression<'a>) {
        walk::walk_parenthesized_expression(self, it);
    }

    fn visit_yield_expression(&mut self, it: &'a YieldExpression<'a>) {
        walk::walk_yield_expression(self, it);
    }

    fn visit_import_expression(&mut self, it: &'a ImportExpression<'a>) {
        walk::walk_import_expression(self, it);
    }

    fn visit_block_statement(&mut self, it: &'a BlockStatement<'a>) {
        walk::walk_block_statement(self, it);
    }

    fn visit_variable_declaration(&mut self, it: &'a VariableDeclaration<'a>) {
        walk::walk_variable_declaration(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &'a VariableDeclarator<'a>) {
        walk::walk_variable_declarator(self, it);
    }

    fn visit_empty_statement(&mut self, it: &'a EmptyStatement) {
        walk::walk_empty_statement(self, it);
    }

    fn visit_debugger_statement(&mut self, it: &'a DebuggerStatement) {
        walk::walk_debugger_statement(self, it);
    }

    fn visit_expression_statement(&mut self, it: &'a ExpressionStatement<'a>) {
        walk::walk_expression_statement(self, it);
    }

    fn visit_if_statement(&mut self, it: &'a IfStatement<'a>) {
        walk::walk_if_statement(self, it);
    }

    fn visit_do_while_statement(&mut self, it: &'a DoWhileStatement<'a>) {
        walk::walk_do_while_statement(self, it);
    }

    fn visit_while_statement(&mut self, it: &'a WhileStatement<'a>) {
        walk::walk_while_statement(self, it);
    }

    fn visit_for_statement(&mut self, it: &'a ForStatement<'a>) {
        walk::walk_for_statement(self, it);
    }

    fn visit_for_in_statement(&mut self, it: &'a ForInStatement<'a>) {
        walk::walk_for_in_statement(self, it);
    }

    fn visit_for_of_statement(&mut self, it: &'a ForOfStatement<'a>) {
        walk::walk_for_of_statement(self, it);
    }

    fn visit_continue_statement(&mut self, it: &'a ContinueStatement<'a>) {
        walk::walk_continue_statement(self, it);
    }

    fn visit_break_statement(&mut self, it: &'a BreakStatement<'a>) {
        walk::walk_break_statement(self, it);
    }

    fn visit_return_statement(&mut self, it: &'a ReturnStatement<'a>) {
        walk::walk_return_statement(self, it);
    }

    fn visit_with_statement(&mut self, it: &'a WithStatement<'a>) {
        walk::walk_with_statement(self, it);
    }

    fn visit_switch_statement(&mut self, it: &'a SwitchStatement<'a>) {
        walk::walk_switch_statement(self, it);
    }

    fn visit_switch_case(&mut self, it: &'a SwitchCase<'a>) {
        walk::walk_switch_case(self, it);
    }

    fn visit_labeled_statement(&mut self, it: &'a LabeledStatement<'a>) {
        walk::walk_labeled_statement(self, it);
    }

    fn visit_throw_statement(&mut self, it: &'a ThrowStatement<'a>) {
        walk::walk_throw_statement(self, it);
    }

    fn visit_try_statement(&mut self, it: &'a TryStatement<'a>) {
        walk::walk_try_statement(self, it);
    }

    fn visit_catch_clause(&mut self, it: &'a CatchClause<'a>) {
        walk::walk_catch_clause(self, it);
    }

    fn visit_catch_parameter(&mut self, it: &'a CatchParameter<'a>) {
        walk::walk_catch_parameter(self, it);
    }

    fn visit_assignment_pattern(&mut self, it: &'a AssignmentPattern<'a>) {
        walk::walk_assignment_pattern(self, it);
    }

    fn visit_object_pattern(&mut self, it: &'a ObjectPattern<'a>) {
        walk::walk_object_pattern(self, it);
    }

    fn visit_binding_property(&mut self, it: &'a BindingProperty<'a>) {
        walk::walk_binding_property(self, it);
    }

    fn visit_array_pattern(&mut self, it: &'a ArrayPattern<'a>) {
        walk::walk_array_pattern(self, it);
    }

    fn visit_binding_rest_element(&mut self, it: &'a BindingRestElement<'a>) {
        walk::walk_binding_rest_element(self, it);
    }

    fn visit_function(&mut self, it: &'a Function<'a>) {
        walk::walk_function(self, it);
    }

    fn visit_formal_parameters(&mut self, it: &'a FormalParameters<'a>) {
        walk::walk_formal_parameters(self, it);
    }

    fn visit_formal_parameter(&mut self, it: &'a FormalParameter<'a>) {
        walk::walk_formal_parameter(self, it);
    }

    fn visit_formal_parameter_rest(&mut self, it: &'a FormalParameterRest<'a>) {
        walk::walk_formal_parameter_rest(self, it);
    }

    fn visit_function_body(&mut self, it: &'a FunctionBody<'a>) {
        walk::walk_function_body(self, it);
    }

    fn visit_arrow_function_expression(&mut self, it: &'a ArrowFunctionExpression<'a>) {
        walk::walk_arrow_function_expression(self, it);
    }

    fn visit_class(&mut self, it: &'a Class<'a>) {
        walk::walk_class(self, it);
    }

    fn visit_class_heritage(&mut self, it: &'a ClassHeritage<'a>) {
        walk::walk_class_heritage(self, it);
    }

    fn visit_class_body(&mut self, it: &'a ClassBody<'a>) {
        walk::walk_class_body(self, it);
    }

    fn visit_method_definition(&mut self, it: &'a MethodDefinition<'a>) {
        walk::walk_method_definition(self, it);
    }

    fn visit_property_definition(&mut self, it: &'a PropertyDefinition<'a>) {
        walk::walk_property_definition(self, it);
    }

    fn visit_static_block(&mut self, it: &'a StaticBlock<'a>) {
        walk::walk_static_block(self, it);
    }

    fn visit_import_declaration(&mut self, it: &'a ImportDeclaration<'a>) {
        walk::walk_import_declaration(self, it);
    }

    fn visit_import_specifier(&mut self, it: &'a ImportSpecifier<'a>) {
        walk::walk_import_specifier(self, it);
    }

    fn visit_import_default_specifier(&mut self, it: &'a ImportDefaultSpecifier<'a>) {
        walk::walk_import_default_specifier(self, it);
    }

    fn visit_import_namespace_specifier(&mut self, it: &'a ImportNamespaceSpecifier<'a>) {
        walk::walk_import_namespace_specifier(self, it);
    }

    fn visit_with_clause(&mut self, it: &'a WithClause<'a>) {
        walk::walk_with_clause(self, it);
    }

    fn visit_import_attribute(&mut self, it: &'a ImportAttribute<'a>) {
        walk::walk_import_attribute(self, it);
    }

    fn visit_export_declaration(&mut self, it: &'a ExportDeclaration<'a>) {
        walk::walk_export_declaration(self, it);
    }

    fn visit_export_named_declaration(&mut self, it: &'a ExportNamedDeclaration<'a>) {
        walk::walk_export_named_declaration(self, it);
    }

    fn visit_export_from_declaration(&mut self, it: &'a ExportFromDeclaration<'a>) {
        walk::walk_export_from_declaration(self, it);
    }

    fn visit_export_default_declaration(&mut self, it: &'a ExportDefaultDeclaration<'a>) {
        walk::walk_export_default_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &'a ExportAllDeclaration<'a>) {
        walk::walk_export_all_declaration(self, it);
    }

    fn visit_export_specifier(&mut self, it: &'a ExportSpecifier<'a>) {
        walk::walk_export_specifier(self, it);
    }

    fn visit_expression(&mut self, it: &'a Expression<'a>) {
        walk::walk_expression(self, it);
    }

    fn visit_array_expression_element(&mut self, it: &'a ArrayExpressionElement<'a>) {
        walk::walk_array_expression_element(self, it);
    }

    fn visit_object_property_kind(&mut self, it: &'a ObjectPropertyKind<'a>) {
        walk::walk_object_property_kind(self, it);
    }

    fn visit_property_key(&mut self, it: &'a PropertyKey<'a>) {
        walk::walk_property_key(self, it);
    }

    fn visit_argument(&mut self, it: &'a Argument<'a>) {
        walk::walk_argument(self, it);
    }

    fn visit_assignment_target(&mut self, it: &'a AssignmentTarget<'a>) {
        walk::walk_assignment_target(self, it);
    }

    fn visit_simple_assignment_target(&mut self, it: &'a SimpleAssignmentTarget<'a>) {
        walk::walk_simple_assignment_target(self, it);
    }

    fn visit_assignment_target_maybe_default(&mut self, it: &'a AssignmentTargetMaybeDefault<'a>) {
        walk::walk_assignment_target_maybe_default(self, it);
    }

    fn visit_assignment_target_property(&mut self, it: &'a AssignmentTargetProperty<'a>) {
        walk::walk_assignment_target_property(self, it);
    }

    fn visit_chain_element(&mut self, it: &'a ChainElement<'a>) {
        walk::walk_chain_element(self, it);
    }

    fn visit_statement(&mut self, it: &'a Statement<'a>) {
        walk::walk_statement(self, it);
    }

    fn visit_declaration(&mut self, it: &'a Declaration<'a>) {
        walk::walk_declaration(self, it);
    }

    fn visit_for_statement_init(&mut self, it: &'a ForStatementInit<'a>) {
        walk::walk_for_statement_init(self, it);
    }

    fn visit_for_statement_left(&mut self, it: &'a ForStatementLeft<'a>) {
        walk::walk_for_statement_left(self, it);
    }

    fn visit_binding_pattern(&mut self, it: &'a BindingPattern<'a>) {
        walk::walk_binding_pattern(self, it);
    }

    fn visit_arrow_function_body(&mut self, it: &'a ArrowFunctionBody<'a>) {
        walk::walk_arrow_function_body(self, it);
    }

    fn visit_class_element(&mut self, it: &'a ClassElement<'a>) {
        walk::walk_class_element(self, it);
    }

    fn visit_import_declaration_specifier(&mut self, it: &'a ImportDeclarationSpecifier<'a>) {
        walk::walk_import_declaration_specifier(self, it);
    }

    fn visit_import_attribute_key(&mut self, it: &'a ImportAttributeKey<'a>) {
        walk::walk_import_attribute_key(self, it);
    }

    fn visit_export_default_declaration_kind(&mut self, it: &'a ExportDefaultDeclarationKind<'a>) {
        walk::walk_export_default_declaration_kind(self, it);
    }

    fn visit_module_export_name(&mut self, it: &'a ModuleExportName<'a>) {
        walk::walk_module_export_name(self, it);
    }
}

pub mod walk {
    //! The walks [`Visit`]'s methods make by default.

    use super::super::ast::*;
    use super::{AstKind, Visit};

    pub fn walk_program<'a, V: Visit<'a>>(v: &mut V, it: &'a Program<'a>) {
        v.enter_node(AstKind::Program(it));
        if let Some(item) = &it.hashbang {
            v.visit_hashbang(item);
        }
        for item in it.directives.iter() {
            v.visit_directive(item);
        }
        for item in it.body.iter() {
            v.visit_statement(item);
        }
        v.leave_node(AstKind::Program(it));
    }

    pub fn walk_hashbang<'a, V: Visit<'a>>(v: &mut V, it: &'a Hashbang<'a>) {
        v.enter_node(AstKind::Hashbang(it));
        v.leave_node(AstKind::Hashbang(it));
    }

    pub fn walk_directive<'a, V: Visit<'a>>(v: &mut V, it: &'a Directive<'a>) {
        v.enter_node(AstKind::Directive(it));
        v.visit_string_literal(&it.expression);
        v.leave_node(AstKind::Directive(it));
    }

    pub fn walk_boolean_literal<'a, V: Visit<'a>>(v: &mut V, it: &'a BooleanLiteral) {
        v.enter_node(AstKind::BooleanLiteral(it));
        v.leave_node(AstKind::BooleanLiteral(it));
    }

    pub fn walk_null_literal<'a, V: Visit<'a>>(v: &mut V, it: &'a NullLiteral) {
        v.enter_node(AstKind::NullLiteral(it));
        v.leave_node(AstKind::NullLiteral(it));
    }

    pub fn walk_numeric_literal<'a, V: Visit<'a>>(v: &mut V, it: &'a NumericLiteral<'a>) {
        v.enter_node(AstKind::NumericLiteral(it));
        v.leave_node(AstKind::NumericLiteral(it));
    }

    pub fn walk_big_int_literal<'a, V: Visit<'a>>(v: &mut V, it: &'a BigIntLiteral<'a>) {
        v.enter_node(AstKind::BigIntLiteral(it));
        v.leave_node(AstKind::BigIntLiteral(it));
    }

    pub fn walk_string_literal<'a, V: Visit<'a>>(v: &mut V, it: &'a StringLiteral<'a>) {
        v.enter_node(AstKind::StringLiteral(it));
        v.leave_node(AstKind::StringLiteral(it));
    }

    pub fn walk_reg_exp_literal<'a, V: Visit<'a>>(v: &mut V, it: &'a RegExpLiteral<'a>) {
        v.enter_node(AstKind::RegExpLiteral(it));
        v.leave_node(AstKind::RegExpLiteral(it));
    }

    pub fn walk_template_literal<'a, V: Visit<'a>>(v: &mut V, it: &'a TemplateLiteral<'a>) {
        v.enter_node(AstKind::TemplateLiteral(it));
        for item in it.quasis.iter() {
            v.visit_template_element(item);
        }
        for item in it.expressions.iter() {
            v.visit_expression(item);
        }
        v.leave_node(AstKind::TemplateLiteral(it));
    }

    pub fn walk_template_element<'a, V: Visit<'a>>(v: &mut V, it: &'a TemplateElement<'a>) {
        v.enter_node(AstKind::TemplateElement(it));
        v.leave_node(AstKind::TemplateElement(it));
    }

    pub fn walk_identifier_name<'a, V: Visit<'a>>(v: &mut V, it: &'a IdentifierName<'a>) {
        v.enter_node(AstKind::IdentifierName(it));
        v.leave_node(AstKind::IdentifierName(it));
    }

    pub fn walk_identifier_reference<'a, V: Visit<'a>>(v: &mut V, it: &'a IdentifierReference<'a>) {
        v.enter_node(AstKind::IdentifierReference(it));
        v.leave_node(AstKind::IdentifierReference(it));
    }

    pub fn walk_binding_identifier<'a, V: Visit<'a>>(v: &mut V, it: &'a BindingIdentifier<'a>) {
        v.enter_node(AstKind::BindingIdentifier(it));
        v.leave_node(AstKind::BindingIdentifier(it));
    }

    pub fn walk_label_identifier<'a, V: Visit<'a>>(v: &mut V, it: &'a LabelIdentifier<'a>) {
        v.enter_node(AstKind::LabelIdentifier(it));
        v.leave_node(AstKind::LabelIdentifier(it));
    }

    pub fn walk_private_identifier<'a, V: Visit<'a>>(v: &mut V, it: &'a PrivateIdentifier<'a>) {
        v.enter_node(AstKind::PrivateIdentifier(it));
        v.leave_node(AstKind::PrivateIdentifier(it));
    }

    pub fn walk_super<'a, V: Visit<'a>>(v: &mut V, it: &'a Super) {
        v.enter_node(AstKind::Super(it));
        v.leave_node(AstKind::Super(it));
    }

    pub fn walk_this_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a ThisExpression) {
        v.enter_node(AstKind::ThisExpression(it));
        v.leave_node(AstKind::ThisExpression(it));
    }

    pub fn walk_import_meta<'a, V: Visit<'a>>(v: &mut V, it: &'a ImportMeta) {
        v.enter_node(AstKind::ImportMeta(it));
        v.leave_node(AstKind::ImportMeta(it));
    }

    pub fn walk_new_target<'a, V: Visit<'a>>(v: &mut V, it: &'a NewTarget) {
        v.enter_node(AstKind::NewTarget(it));
        v.leave_node(AstKind::NewTarget(it));
    }

    pub fn walk_elision<'a, V: Visit<'a>>(v: &mut V, it: &'a Elision) {
        v.enter_node(AstKind::Elision(it));
        v.leave_node(AstKind::Elision(it));
    }

    pub fn walk_array_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a ArrayExpression<'a>) {
        v.enter_node(AstKind::ArrayExpression(it));
        for item in it.elements.iter() {
            v.visit_array_expression_element(item);
        }
        v.leave_node(AstKind::ArrayExpression(it));
    }

    pub fn walk_object_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a ObjectExpression<'a>) {
        v.enter_node(AstKind::ObjectExpression(it));
        for item in it.properties.iter() {
            v.visit_object_property_kind(item);
        }
        v.leave_node(AstKind::ObjectExpression(it));
    }

    pub fn walk_object_property<'a, V: Visit<'a>>(v: &mut V, it: &'a ObjectProperty<'a>) {
        v.enter_node(AstKind::ObjectProperty(it));
        v.visit_property_key(&it.key);
        v.visit_expression(&it.value);
        v.leave_node(AstKind::ObjectProperty(it));
    }

    pub fn walk_tagged_template_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a TaggedTemplateExpression<'a>,
    ) {
        v.enter_node(AstKind::TaggedTemplateExpression(it));
        v.visit_expression(&it.tag);
        v.visit_template_literal(&it.quasi);
        v.leave_node(AstKind::TaggedTemplateExpression(it));
    }

    pub fn walk_computed_member_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ComputedMemberExpression<'a>,
    ) {
        v.enter_node(AstKind::ComputedMemberExpression(it));
        v.visit_expression(&it.object);
        v.visit_expression(&it.expression);
        v.leave_node(AstKind::ComputedMemberExpression(it));
    }

    pub fn walk_static_member_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a StaticMemberExpression<'a>,
    ) {
        v.enter_node(AstKind::StaticMemberExpression(it));
        v.visit_expression(&it.object);
        v.visit_identifier_name(&it.property);
        v.leave_node(AstKind::StaticMemberExpression(it));
    }

    pub fn walk_private_field_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a PrivateFieldExpression<'a>,
    ) {
        v.enter_node(AstKind::PrivateFieldExpression(it));
        v.visit_expression(&it.object);
        v.visit_private_identifier(&it.field);
        v.leave_node(AstKind::PrivateFieldExpression(it));
    }

    pub fn walk_call_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a CallExpression<'a>) {
        v.enter_node(AstKind::CallExpression(it));
        v.visit_expression(&it.callee);
        for item in it.arguments.iter() {
            v.visit_argument(item);
        }
        v.leave_node(AstKind::CallExpression(it));
    }

    pub fn walk_new_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a NewExpression<'a>) {
        v.enter_node(AstKind::NewExpression(it));
        v.visit_expression(&it.callee);
        for item in it.arguments.iter() {
            v.visit_argument(item);
        }
        v.leave_node(AstKind::NewExpression(it));
    }

    pub fn walk_spread_element<'a, V: Visit<'a>>(v: &mut V, it: &'a SpreadElement<'a>) {
        v.enter_node(AstKind::SpreadElement(it));
        v.visit_expression(&it.argument);
        v.leave_node(AstKind::SpreadElement(it));
    }

    pub fn walk_update_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a UpdateExpression<'a>) {
        v.enter_node(AstKind::UpdateExpression(it));
        v.visit_simple_assignment_target(&it.argument);
        v.leave_node(AstKind::UpdateExpression(it));
    }

    pub fn walk_unary_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a UnaryExpression<'a>) {
        v.enter_node(AstKind::UnaryExpression(it));
        v.visit_expression(&it.argument);
        v.leave_node(AstKind::UnaryExpression(it));
    }

    pub fn walk_binary_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a BinaryExpression<'a>) {
        v.enter_node(AstKind::BinaryExpression(it));
        v.visit_expression(&it.left);
        v.visit_expression(&it.right);
        v.leave_node(AstKind::BinaryExpression(it));
    }

    pub fn walk_private_in_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a PrivateInExpression<'a>,
    ) {
        v.enter_node(AstKind::PrivateInExpression(it));
        v.visit_private_identifier(&it.left);
        v.visit_expression(&it.right);
        v.leave_node(AstKind::PrivateInExpression(it));
    }

    pub fn walk_logical_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a LogicalExpression<'a>) {
        v.enter_node(AstKind::LogicalExpression(it));
        v.visit_expression(&it.left);
        v.visit_expression(&it.right);
        v.leave_node(AstKind::LogicalExpression(it));
    }

    pub fn walk_conditional_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ConditionalExpression<'a>,
    ) {
        v.enter_node(AstKind::ConditionalExpression(it));
        v.visit_expression(&it.test);
        v.visit_expression(&it.consequent);
        v.visit_expression(&it.alternate);
        v.leave_node(AstKind::ConditionalExpression(it));
    }

    pub fn walk_assignment_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a AssignmentExpression<'a>,
    ) {
        v.enter_node(AstKind::AssignmentExpression(it));
        v.visit_assignment_target(&it.left);
        v.visit_expression(&it.right);
        v.leave_node(AstKind::AssignmentExpression(it));
    }

    pub fn walk_array_assignment_target<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ArrayAssignmentTarget<'a>,
    ) {
        v.enter_node(AstKind::ArrayAssignmentTarget(it));
        for item in it.elements.iter().flatten() {
            v.visit_assignment_target_maybe_default(item);
        }
        if let Some(item) = &it.rest {
            v.visit_assignment_target_rest(item);
        }
        v.leave_node(AstKind::ArrayAssignmentTarget(it));
    }

    pub fn walk_object_assignment_target<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ObjectAssignmentTarget<'a>,
    ) {
        v.enter_node(AstKind::ObjectAssignmentTarget(it));
        for item in it.properties.iter() {
            v.visit_assignment_target_property(item);
        }
        if let Some(item) = &it.rest {
            v.visit_assignment_target_rest(item);
        }
        v.leave_node(AstKind::ObjectAssignmentTarget(it));
    }

    pub fn walk_assignment_target_rest<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a AssignmentTargetRest<'a>,
    ) {
        v.enter_node(AstKind::AssignmentTargetRest(it));
        v.visit_assignment_target(&it.target);
        v.leave_node(AstKind::AssignmentTargetRest(it));
    }

    pub fn walk_assignment_target_with_default<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a AssignmentTargetWithDefault<'a>,
    ) {
        v.enter_node(AstKind::AssignmentTargetWithDefault(it));
        v.visit_assignment_target(&it.binding);
        v.visit_expression(&it.init);
        v.leave_node(AstKind::AssignmentTargetWithDefault(it));
    }

    pub fn walk_assignment_target_property_identifier<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a AssignmentTargetPropertyIdentifier<'a>,
    ) {
        v.enter_node(AstKind::AssignmentTargetPropertyIdentifier(it));
        v.visit_identifier_reference(&it.binding);
        if let Some(item) = &it.init {
            v.visit_expression(item);
        }
        v.leave_node(AstKind::AssignmentTargetPropertyIdentifier(it));
    }

    pub fn walk_assignment_target_property_property<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a AssignmentTargetPropertyProperty<'a>,
    ) {
        v.enter_node(AstKind::AssignmentTargetPropertyProperty(it));
        v.visit_property_key(&it.name);
        v.visit_assignment_target_maybe_default(&it.binding);
        v.leave_node(AstKind::AssignmentTargetPropertyProperty(it));
    }

    pub fn walk_sequence_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a SequenceExpression<'a>) {
        v.enter_node(AstKind::SequenceExpression(it));
        for item in it.expressions.iter() {
            v.visit_expression(item);
        }
        v.leave_node(AstKind::SequenceExpression(it));
    }

    pub fn walk_await_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a AwaitExpression<'a>) {
        v.enter_node(AstKind::AwaitExpression(it));
        v.visit_expression(&it.argument);
        v.leave_node(AstKind::AwaitExpression(it));
    }

    pub fn walk_chain_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a ChainExpression<'a>) {
        v.enter_node(AstKind::ChainExpression(it));
        v.visit_chain_element(&it.expression);
        v.leave_node(AstKind::ChainExpression(it));
    }

    pub fn walk_parenthesized_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ParenthesizedExpression<'a>,
    ) {
        v.enter_node(AstKind::ParenthesizedExpression(it));
        v.visit_expression(&it.expression);
        v.leave_node(AstKind::ParenthesizedExpression(it));
    }

    pub fn walk_yield_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a YieldExpression<'a>) {
        v.enter_node(AstKind::YieldExpression(it));
        if let Some(item) = &it.argument {
            v.visit_expression(item);
        }
        v.leave_node(AstKind::YieldExpression(it));
    }

    pub fn walk_import_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a ImportExpression<'a>) {
        v.enter_node(AstKind::ImportExpression(it));
        v.visit_expression(&it.source);
        if let Some(item) = &it.options {
            v.visit_expression(item);
        }
        v.leave_node(AstKind::ImportExpression(it));
    }

    pub fn walk_block_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a BlockStatement<'a>) {
        v.enter_node(AstKind::BlockStatement(it));
        for item in it.body.iter() {
            v.visit_statement(item);
        }
        v.leave_node(AstKind::BlockStatement(it));
    }

    pub fn walk_variable_declaration<'a, V: Visit<'a>>(v: &mut V, it: &'a VariableDeclaration<'a>) {
        v.enter_node(AstKind::VariableDeclaration(it));
        for item in it.declarations.iter() {
            v.visit_variable_declarator(item);
        }
        v.leave_node(AstKind::VariableDeclaration(it));
    }

    pub fn walk_variable_declarator<'a, V: Visit<'a>>(v: &mut V, it: &'a VariableDeclarator<'a>) {
        v.enter_node(AstKind::VariableDeclarator(it));
        v.visit_binding_pattern(&it.id);
        if let Some(item) = &it.init {
            v.visit_expression(item);
        }
        v.leave_node(AstKind::VariableDeclarator(it));
    }

    pub fn walk_empty_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a EmptyStatement) {
        v.enter_node(AstKind::EmptyStatement(it));
        v.leave_node(AstKind::EmptyStatement(it));
    }

    pub fn walk_debugger_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a DebuggerStatement) {
        v.enter_node(AstKind::DebuggerStatement(it));
        v.leave_node(AstKind::DebuggerStatement(it));
    }

    pub fn walk_expression_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a ExpressionStatement<'a>) {
        v.enter_node(AstKind::ExpressionStatement(it));
        v.visit_expression(&it.expression);
        v.leave_node(AstKind::ExpressionStatement(it));
    }

    pub fn walk_if_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a IfStatement<'a>) {
        v.enter_node(AstKind::IfStatement(it));
        v.visit_expression(&it.test);
        v.visit_statement(&it.consequent);
        if let Some(item) = &it.alternate {
            v.visit_statement(item);
        }
        v.leave_node(AstKind::IfStatement(it));
    }

    pub fn walk_do_while_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a DoWhileStatement<'a>) {
        v.enter_node(AstKind::DoWhileStatement(it));
        v.visit_statement(&it.body);
        v.visit_expression(&it.test);
        v.leave_node(AstKind::DoWhileStatement(it));
    }

    pub fn walk_while_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a WhileStatement<'a>) {
        v.enter_node(AstKind::WhileStatement(it));
        v.visit_expression(&it.test);
        v.visit_statement(&it.body);
        v.leave_node(AstKind::WhileStatement(it));
    }

    pub fn walk_for_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a ForStatement<'a>) {
        v.enter_node(AstKind::ForStatement(it));
        if let Some(item) = &it.init {
            v.visit_for_statement_init(item);
        }
        if let Some(item) = &it.test {
            v.visit_expression(item);
        }
        if let Some(item) = &it.update {
            v.visit_expression(item);
        }
        v.visit_statement(&it.body);
        v.leave_node(AstKind::ForStatement(it));
    }

    pub fn walk_for_in_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a ForInStatement<'a>) {
        v.enter_node(AstKind::ForInStatement(it));
        v.visit_for_statement_left(&it.left);
        v.visit_expression(&it.right);
        v.visit_statement(&it.body);
        v.leave_node(AstKind::ForInStatement(it));
    }

    pub fn walk_for_of_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a ForOfStatement<'a>) {
        v.enter_node(AstKind::ForOfStatement(it));
        v.visit_for_statement_left(&it.left);
        v.visit_expression(&it.right);
        v.visit_statement(&it.body);
        v.leave_node(AstKind::ForOfStatement(it));
    }

    pub fn walk_continue_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a ContinueStatement<'a>) {
        v.enter_node(AstKind::ContinueStatement(it));
        if let Some(item) = &it.label {
            v.visit_label_identifier(item);
        }
        v.leave_node(AstKind::ContinueStatement(it));
    }

    pub fn walk_break_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a BreakStatement<'a>) {
        v.enter_node(AstKind::BreakStatement(it));
        if let Some(item) = &it.label {
            v.visit_label_identifier(item);
        }
        v.leave_node(AstKind::BreakStatement(it));
    }

    pub fn walk_return_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a ReturnStatement<'a>) {
        v.enter_node(AstKind::ReturnStatement(it));
        if let Some(item) = &it.argument {
            v.visit_expression(item);
        }
        v.leave_node(AstKind::ReturnStatement(it));
    }

    pub fn walk_with_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a WithStatement<'a>) {
        v.enter_node(AstKind::WithStatement(it));
        v.visit_expression(&it.object);
        v.visit_statement(&it.body);
        v.leave_node(AstKind::WithStatement(it));
    }

    pub fn walk_switch_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a SwitchStatement<'a>) {
        v.enter_node(AstKind::SwitchStatement(it));
        v.visit_expression(&it.discriminant);
        for item in it.cases.iter() {
            v.visit_switch_case(item);
        }
        v.leave_node(AstKind::SwitchStatement(it));
    }

    pub fn walk_switch_case<'a, V: Visit<'a>>(v: &mut V, it: &'a SwitchCase<'a>) {
        v.enter_node(AstKind::SwitchCase(it));
        if let Some(item) = &it.test {
            v.visit_expression(item);
        }
        for item in it.consequent.iter() {
            v.visit_statement(item);
        }
        v.leave_node(AstKind::SwitchCase(it));
    }

    pub fn walk_labeled_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a LabeledStatement<'a>) {
        v.enter_node(AstKind::LabeledStatement(it));
        v.visit_label_identifier(&it.label);
        v.visit_statement(&it.body);
        v.leave_node(AstKind::LabeledStatement(it));
    }

    pub fn walk_throw_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a ThrowStatement<'a>) {
        v.enter_node(AstKind::ThrowStatement(it));
        v.visit_expression(&it.argument);
        v.leave_node(AstKind::ThrowStatement(it));
    }

    pub fn walk_try_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a TryStatement<'a>) {
        v.enter_node(AstKind::TryStatement(it));
        v.visit_block_statement(&it.block);
        if let Some(item) = &it.handler {
            v.visit_catch_clause(item);
        }
        if let Some(item) = &it.finalizer {
            v.visit_block_statement(item);
        }
        v.leave_node(AstKind::TryStatement(it));
    }

    pub fn walk_catch_clause<'a, V: Visit<'a>>(v: &mut V, it: &'a CatchClause<'a>) {
        v.enter_node(AstKind::CatchClause(it));
        if let Some(item) = &it.param {
            v.visit_catch_parameter(item);
        }
        v.visit_block_statement(&it.body);
        v.leave_node(AstKind::CatchClause(it));
    }

    pub fn walk_catch_parameter<'a, V: Visit<'a>>(v: &mut V, it: &'a CatchParameter<'a>) {
        v.enter_node(AstKind::CatchParameter(it));
        v.visit_binding_pattern(&it.pattern);
        v.leave_node(AstKind::CatchParameter(it));
    }

    pub fn walk_assignment_pattern<'a, V: Visit<'a>>(v: &mut V, it: &'a AssignmentPattern<'a>) {
        v.enter_node(AstKind::AssignmentPattern(it));
        v.visit_binding_pattern(&it.left);
        v.visit_expression(&it.right);
        v.leave_node(AstKind::AssignmentPattern(it));
    }

    pub fn walk_object_pattern<'a, V: Visit<'a>>(v: &mut V, it: &'a ObjectPattern<'a>) {
        v.enter_node(AstKind::ObjectPattern(it));
        for item in it.properties.iter() {
            v.visit_binding_property(item);
        }
        if let Some(item) = &it.rest {
            v.visit_binding_rest_element(item);
        }
        v.leave_node(AstKind::ObjectPattern(it));
    }

    pub fn walk_binding_property<'a, V: Visit<'a>>(v: &mut V, it: &'a BindingProperty<'a>) {
        v.enter_node(AstKind::BindingProperty(it));
        v.visit_property_key(&it.key);
        v.visit_binding_pattern(&it.value);
        v.leave_node(AstKind::BindingProperty(it));
    }

    pub fn walk_array_pattern<'a, V: Visit<'a>>(v: &mut V, it: &'a ArrayPattern<'a>) {
        v.enter_node(AstKind::ArrayPattern(it));
        for item in it.elements.iter().flatten() {
            v.visit_binding_pattern(item);
        }
        if let Some(item) = &it.rest {
            v.visit_binding_rest_element(item);
        }
        v.leave_node(AstKind::ArrayPattern(it));
    }

    pub fn walk_binding_rest_element<'a, V: Visit<'a>>(v: &mut V, it: &'a BindingRestElement<'a>) {
        v.enter_node(AstKind::BindingRestElement(it));
        v.visit_binding_pattern(&it.argument);
        v.leave_node(AstKind::BindingRestElement(it));
    }

    pub fn walk_function<'a, V: Visit<'a>>(v: &mut V, it: &'a Function<'a>) {
        v.enter_node(AstKind::Function(it));
        if let Some(item) = &it.id {
            v.visit_binding_identifier(item);
        }
        v.visit_formal_parameters(&it.params);
        if let Some(item) = &it.body {
            v.visit_function_body(item);
        }
        v.leave_node(AstKind::Function(it));
    }

    pub fn walk_formal_parameters<'a, V: Visit<'a>>(v: &mut V, it: &'a FormalParameters<'a>) {
        v.enter_node(AstKind::FormalParameters(it));
        for item in it.items.iter() {
            v.visit_formal_parameter(item);
        }
        if let Some(item) = &it.rest {
            v.visit_formal_parameter_rest(item);
        }
        v.leave_node(AstKind::FormalParameters(it));
    }

    pub fn walk_formal_parameter<'a, V: Visit<'a>>(v: &mut V, it: &'a FormalParameter<'a>) {
        v.enter_node(AstKind::FormalParameter(it));
        v.visit_binding_pattern(&it.pattern);
        if let Some(item) = &it.initializer {
            v.visit_expression(item);
        }
        v.leave_node(AstKind::FormalParameter(it));
    }

    pub fn walk_formal_parameter_rest<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a FormalParameterRest<'a>,
    ) {
        v.enter_node(AstKind::FormalParameterRest(it));
        v.visit_binding_rest_element(&it.rest);
        v.leave_node(AstKind::FormalParameterRest(it));
    }

    pub fn walk_function_body<'a, V: Visit<'a>>(v: &mut V, it: &'a FunctionBody<'a>) {
        v.enter_node(AstKind::FunctionBody(it));
        for item in it.directives.iter() {
            v.visit_directive(item);
        }
        for item in it.statements.iter() {
            v.visit_statement(item);
        }
        v.leave_node(AstKind::FunctionBody(it));
    }

    pub fn walk_arrow_function_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ArrowFunctionExpression<'a>,
    ) {
        v.enter_node(AstKind::ArrowFunctionExpression(it));
        v.visit_formal_parameters(&it.params);
        v.visit_arrow_function_body(&it.body);
        v.leave_node(AstKind::ArrowFunctionExpression(it));
    }

    pub fn walk_class<'a, V: Visit<'a>>(v: &mut V, it: &'a Class<'a>) {
        v.enter_node(AstKind::Class(it));
        if let Some(item) = &it.id {
            v.visit_binding_identifier(item);
        }
        if let Some(item) = &it.heritage {
            v.visit_class_heritage(item);
        }
        v.visit_class_body(&it.body);
        v.leave_node(AstKind::Class(it));
    }

    pub fn walk_class_heritage<'a, V: Visit<'a>>(v: &mut V, it: &'a ClassHeritage<'a>) {
        v.enter_node(AstKind::ClassHeritage(it));
        v.visit_expression(&it.expression);
        v.leave_node(AstKind::ClassHeritage(it));
    }

    pub fn walk_class_body<'a, V: Visit<'a>>(v: &mut V, it: &'a ClassBody<'a>) {
        v.enter_node(AstKind::ClassBody(it));
        for item in it.body.iter() {
            v.visit_class_element(item);
        }
        v.leave_node(AstKind::ClassBody(it));
    }

    pub fn walk_method_definition<'a, V: Visit<'a>>(v: &mut V, it: &'a MethodDefinition<'a>) {
        v.enter_node(AstKind::MethodDefinition(it));
        v.visit_property_key(&it.key);
        v.visit_function(&it.value);
        v.leave_node(AstKind::MethodDefinition(it));
    }

    pub fn walk_property_definition<'a, V: Visit<'a>>(v: &mut V, it: &'a PropertyDefinition<'a>) {
        v.enter_node(AstKind::PropertyDefinition(it));
        v.visit_property_key(&it.key);
        if let Some(item) = &it.value {
            v.visit_expression(item);
        }
        v.leave_node(AstKind::PropertyDefinition(it));
    }

    pub fn walk_static_block<'a, V: Visit<'a>>(v: &mut V, it: &'a StaticBlock<'a>) {
        v.enter_node(AstKind::StaticBlock(it));
        for item in it.body.iter() {
            v.visit_statement(item);
        }
        v.leave_node(AstKind::StaticBlock(it));
    }

    pub fn walk_import_declaration<'a, V: Visit<'a>>(v: &mut V, it: &'a ImportDeclaration<'a>) {
        v.enter_node(AstKind::ImportDeclaration(it));
        for item in it.specifiers.iter().flatten() {
            v.visit_import_declaration_specifier(item);
        }
        v.visit_string_literal(&it.source);
        if let Some(item) = &it.with_clause {
            v.visit_with_clause(item);
        }
        v.leave_node(AstKind::ImportDeclaration(it));
    }

    pub fn walk_import_specifier<'a, V: Visit<'a>>(v: &mut V, it: &'a ImportSpecifier<'a>) {
        v.enter_node(AstKind::ImportSpecifier(it));
        v.visit_module_export_name(&it.imported);
        v.visit_binding_identifier(&it.local);
        v.leave_node(AstKind::ImportSpecifier(it));
    }

    pub fn walk_import_default_specifier<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ImportDefaultSpecifier<'a>,
    ) {
        v.enter_node(AstKind::ImportDefaultSpecifier(it));
        v.visit_binding_identifier(&it.local);
        v.leave_node(AstKind::ImportDefaultSpecifier(it));
    }

    pub fn walk_import_namespace_specifier<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ImportNamespaceSpecifier<'a>,
    ) {
        v.enter_node(AstKind::ImportNamespaceSpecifier(it));
        v.visit_binding_identifier(&it.local);
        v.leave_node(AstKind::ImportNamespaceSpecifier(it));
    }

    pub fn walk_with_clause<'a, V: Visit<'a>>(v: &mut V, it: &'a WithClause<'a>) {
        v.enter_node(AstKind::WithClause(it));
        for item in it.with_entries.iter() {
            v.visit_import_attribute(item);
        }
        v.leave_node(AstKind::WithClause(it));
    }

    pub fn walk_import_attribute<'a, V: Visit<'a>>(v: &mut V, it: &'a ImportAttribute<'a>) {
        v.enter_node(AstKind::ImportAttribute(it));
        v.visit_import_attribute_key(&it.key);
        v.visit_string_literal(&it.value);
        v.leave_node(AstKind::ImportAttribute(it));
    }

    pub fn walk_export_declaration<'a, V: Visit<'a>>(v: &mut V, it: &'a ExportDeclaration<'a>) {
        v.enter_node(AstKind::ExportDeclaration(it));
        v.visit_declaration(&it.declaration);
        v.leave_node(AstKind::ExportDeclaration(it));
    }

    pub fn walk_export_named_declaration<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ExportNamedDeclaration<'a>,
    ) {
        v.enter_node(AstKind::ExportNamedDeclaration(it));
        for item in it.specifiers.iter() {
            v.visit_export_specifier(item);
        }
        v.leave_node(AstKind::ExportNamedDeclaration(it));
    }

    pub fn walk_export_from_declaration<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ExportFromDeclaration<'a>,
    ) {
        v.enter_node(AstKind::ExportFromDeclaration(it));
        for item in it.specifiers.iter() {
            v.visit_export_specifier(item);
        }
        v.visit_string_literal(&it.source);
        if let Some(item) = &it.with_clause {
            v.visit_with_clause(item);
        }
        v.leave_node(AstKind::ExportFromDeclaration(it));
    }

    pub fn walk_export_default_declaration<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ExportDefaultDeclaration<'a>,
    ) {
        v.enter_node(AstKind::ExportDefaultDeclaration(it));
        v.visit_export_default_declaration_kind(&it.declaration);
        v.leave_node(AstKind::ExportDefaultDeclaration(it));
    }

    pub fn walk_export_all_declaration<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ExportAllDeclaration<'a>,
    ) {
        v.enter_node(AstKind::ExportAllDeclaration(it));
        if let Some(item) = &it.exported {
            v.visit_module_export_name(item);
        }
        v.visit_string_literal(&it.source);
        if let Some(item) = &it.with_clause {
            v.visit_with_clause(item);
        }
        v.leave_node(AstKind::ExportAllDeclaration(it));
    }

    pub fn walk_export_specifier<'a, V: Visit<'a>>(v: &mut V, it: &'a ExportSpecifier<'a>) {
        v.enter_node(AstKind::ExportSpecifier(it));
        v.visit_module_export_name(&it.local);
        v.visit_module_export_name(&it.exported);
        v.leave_node(AstKind::ExportSpecifier(it));
    }

    pub fn walk_expression<'a, V: Visit<'a>>(v: &mut V, it: &'a Expression<'a>) {
        match it {
            Expression::BooleanLiteral(it) => v.visit_boolean_literal(it),
            Expression::NullLiteral(it) => v.visit_null_literal(it),
            Expression::NumericLiteral(it) => v.visit_numeric_literal(it),
            Expression::BigIntLiteral(it) => v.visit_big_int_literal(it),
            Expression::RegExpLiteral(it) => v.visit_reg_exp_literal(it),
            Expression::StringLiteral(it) => v.visit_string_literal(it),
            Expression::TemplateLiteral(it) => v.visit_template_literal(it),
            Expression::Identifier(it) => v.visit_identifier_reference(it),
            Expression::Super(it) => v.visit_super(it),
            Expression::ArrayExpression(it) => v.visit_array_expression(it),
            Expression::ArrowFunctionExpression(it) => v.visit_arrow_function_expression(it),
            Expression::AssignmentExpression(it) => v.visit_assignment_expression(it),
            Expression::AwaitExpression(it) => v.visit_await_expression(it),
            Expression::BinaryExpression(it) => v.visit_binary_expression(it),
            Expression::CallExpression(it) => v.visit_call_expression(it),
            Expression::ChainExpression(it) => v.visit_chain_expression(it),
            Expression::ClassExpression(it) => v.visit_class(it),
            Expression::ConditionalExpression(it) => v.visit_conditional_expression(it),
            Expression::FunctionExpression(it) => v.visit_function(it),
            Expression::ImportExpression(it) => v.visit_import_expression(it),
            Expression::LogicalExpression(it) => v.visit_logical_expression(it),
            Expression::NewExpression(it) => v.visit_new_expression(it),
            Expression::ObjectExpression(it) => v.visit_object_expression(it),
            Expression::ParenthesizedExpression(it) => v.visit_parenthesized_expression(it),
            Expression::SequenceExpression(it) => v.visit_sequence_expression(it),
            Expression::TaggedTemplateExpression(it) => v.visit_tagged_template_expression(it),
            Expression::ThisExpression(it) => v.visit_this_expression(it),
            Expression::UnaryExpression(it) => v.visit_unary_expression(it),
            Expression::UpdateExpression(it) => v.visit_update_expression(it),
            Expression::YieldExpression(it) => v.visit_yield_expression(it),
            Expression::PrivateInExpression(it) => v.visit_private_in_expression(it),
            Expression::ImportMeta(it) => v.visit_import_meta(it),
            Expression::NewTarget(it) => v.visit_new_target(it),
            Expression::ComputedMemberExpression(it) => v.visit_computed_member_expression(it),
            Expression::StaticMemberExpression(it) => v.visit_static_member_expression(it),
            Expression::PrivateFieldExpression(it) => v.visit_private_field_expression(it),
        }
    }

    pub fn walk_array_expression_element<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ArrayExpressionElement<'a>,
    ) {
        match it {
            ArrayExpressionElement::SpreadElement(it) => v.visit_spread_element(it),
            ArrayExpressionElement::Elision(it) => v.visit_elision(it),
            ArrayExpressionElement::Expression(it) => v.visit_expression(it),
        }
    }

    pub fn walk_object_property_kind<'a, V: Visit<'a>>(v: &mut V, it: &'a ObjectPropertyKind<'a>) {
        match it {
            ObjectPropertyKind::ObjectProperty(it) => v.visit_object_property(it),
            ObjectPropertyKind::SpreadProperty(it) => v.visit_spread_element(it),
        }
    }

    pub fn walk_property_key<'a, V: Visit<'a>>(v: &mut V, it: &'a PropertyKey<'a>) {
        match it {
            PropertyKey::StaticIdentifier(it) => v.visit_identifier_name(it),
            PropertyKey::PrivateIdentifier(it) => v.visit_private_identifier(it),
            PropertyKey::Expression(it) => v.visit_expression(it),
        }
    }

    pub fn walk_argument<'a, V: Visit<'a>>(v: &mut V, it: &'a Argument<'a>) {
        match it {
            Argument::SpreadElement(it) => v.visit_spread_element(it),
            Argument::Expression(it) => v.visit_expression(it),
        }
    }

    pub fn walk_assignment_target<'a, V: Visit<'a>>(v: &mut V, it: &'a AssignmentTarget<'a>) {
        match it {
            AssignmentTarget::AssignmentTargetIdentifier(it) => v.visit_identifier_reference(it),
            AssignmentTarget::ComputedMemberExpression(it) => {
                v.visit_computed_member_expression(it)
            }
            AssignmentTarget::StaticMemberExpression(it) => v.visit_static_member_expression(it),
            AssignmentTarget::PrivateFieldExpression(it) => v.visit_private_field_expression(it),
            AssignmentTarget::CallExpression(it) => v.visit_call_expression(it),
            AssignmentTarget::ArrayAssignmentTarget(it) => v.visit_array_assignment_target(it),
            AssignmentTarget::ObjectAssignmentTarget(it) => v.visit_object_assignment_target(it),
        }
    }

    pub fn walk_simple_assignment_target<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a SimpleAssignmentTarget<'a>,
    ) {
        match it {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(it) => {
                v.visit_identifier_reference(it)
            }
            SimpleAssignmentTarget::ComputedMemberExpression(it) => {
                v.visit_computed_member_expression(it)
            }
            SimpleAssignmentTarget::StaticMemberExpression(it) => {
                v.visit_static_member_expression(it)
            }
            SimpleAssignmentTarget::PrivateFieldExpression(it) => {
                v.visit_private_field_expression(it)
            }
            SimpleAssignmentTarget::CallExpression(it) => v.visit_call_expression(it),
        }
    }

    pub fn walk_assignment_target_maybe_default<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a AssignmentTargetMaybeDefault<'a>,
    ) {
        match it {
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(it) => {
                v.visit_assignment_target_with_default(it)
            }
            AssignmentTargetMaybeDefault::AssignmentTarget(it) => v.visit_assignment_target(it),
        }
    }

    pub fn walk_assignment_target_property<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a AssignmentTargetProperty<'a>,
    ) {
        match it {
            AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(it) => {
                v.visit_assignment_target_property_identifier(it)
            }
            AssignmentTargetProperty::AssignmentTargetPropertyProperty(it) => {
                v.visit_assignment_target_property_property(it)
            }
        }
    }

    pub fn walk_chain_element<'a, V: Visit<'a>>(v: &mut V, it: &'a ChainElement<'a>) {
        match it {
            ChainElement::CallExpression(it) => v.visit_call_expression(it),
            ChainElement::ComputedMemberExpression(it) => v.visit_computed_member_expression(it),
            ChainElement::StaticMemberExpression(it) => v.visit_static_member_expression(it),
            ChainElement::PrivateFieldExpression(it) => v.visit_private_field_expression(it),
        }
    }

    pub fn walk_statement<'a, V: Visit<'a>>(v: &mut V, it: &'a Statement<'a>) {
        match it {
            Statement::BlockStatement(it) => v.visit_block_statement(it),
            Statement::BreakStatement(it) => v.visit_break_statement(it),
            Statement::ContinueStatement(it) => v.visit_continue_statement(it),
            Statement::DebuggerStatement(it) => v.visit_debugger_statement(it),
            Statement::DoWhileStatement(it) => v.visit_do_while_statement(it),
            Statement::EmptyStatement(it) => v.visit_empty_statement(it),
            Statement::ExpressionStatement(it) => v.visit_expression_statement(it),
            Statement::ForInStatement(it) => v.visit_for_in_statement(it),
            Statement::ForOfStatement(it) => v.visit_for_of_statement(it),
            Statement::ForStatement(it) => v.visit_for_statement(it),
            Statement::IfStatement(it) => v.visit_if_statement(it),
            Statement::LabeledStatement(it) => v.visit_labeled_statement(it),
            Statement::ReturnStatement(it) => v.visit_return_statement(it),
            Statement::SwitchStatement(it) => v.visit_switch_statement(it),
            Statement::ThrowStatement(it) => v.visit_throw_statement(it),
            Statement::TryStatement(it) => v.visit_try_statement(it),
            Statement::WhileStatement(it) => v.visit_while_statement(it),
            Statement::WithStatement(it) => v.visit_with_statement(it),
            Statement::VariableDeclaration(it) => v.visit_variable_declaration(it),
            Statement::FunctionDeclaration(it) => v.visit_function(it),
            Statement::ClassDeclaration(it) => v.visit_class(it),
            Statement::ImportDeclaration(it) => v.visit_import_declaration(it),
            Statement::ExportAllDeclaration(it) => v.visit_export_all_declaration(it),
            Statement::ExportDefaultDeclaration(it) => v.visit_export_default_declaration(it),
            Statement::ExportDeclaration(it) => v.visit_export_declaration(it),
            Statement::ExportNamedDeclaration(it) => v.visit_export_named_declaration(it),
            Statement::ExportFromDeclaration(it) => v.visit_export_from_declaration(it),
        }
    }

    pub fn walk_declaration<'a, V: Visit<'a>>(v: &mut V, it: &'a Declaration<'a>) {
        match it {
            Declaration::VariableDeclaration(it) => v.visit_variable_declaration(it),
            Declaration::FunctionDeclaration(it) => v.visit_function(it),
            Declaration::ClassDeclaration(it) => v.visit_class(it),
        }
    }

    pub fn walk_for_statement_init<'a, V: Visit<'a>>(v: &mut V, it: &'a ForStatementInit<'a>) {
        match it {
            ForStatementInit::VariableDeclaration(it) => v.visit_variable_declaration(it),
            ForStatementInit::Expression(it) => v.visit_expression(it),
        }
    }

    pub fn walk_for_statement_left<'a, V: Visit<'a>>(v: &mut V, it: &'a ForStatementLeft<'a>) {
        match it {
            ForStatementLeft::VariableDeclaration(it) => v.visit_variable_declaration(it),
            ForStatementLeft::AssignmentTarget(it) => v.visit_assignment_target(it),
        }
    }

    pub fn walk_binding_pattern<'a, V: Visit<'a>>(v: &mut V, it: &'a BindingPattern<'a>) {
        match it {
            BindingPattern::BindingIdentifier(it) => v.visit_binding_identifier(it),
            BindingPattern::ObjectPattern(it) => v.visit_object_pattern(it),
            BindingPattern::ArrayPattern(it) => v.visit_array_pattern(it),
            BindingPattern::AssignmentPattern(it) => v.visit_assignment_pattern(it),
        }
    }

    pub fn walk_arrow_function_body<'a, V: Visit<'a>>(v: &mut V, it: &'a ArrowFunctionBody<'a>) {
        match it {
            ArrowFunctionBody::FunctionBody(it) => v.visit_function_body(it),
            ArrowFunctionBody::Expression(it) => v.visit_expression(it),
        }
    }

    pub fn walk_class_element<'a, V: Visit<'a>>(v: &mut V, it: &'a ClassElement<'a>) {
        match it {
            ClassElement::StaticBlock(it) => v.visit_static_block(it),
            ClassElement::MethodDefinition(it) => v.visit_method_definition(it),
            ClassElement::PropertyDefinition(it) => v.visit_property_definition(it),
        }
    }

    pub fn walk_import_declaration_specifier<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ImportDeclarationSpecifier<'a>,
    ) {
        match it {
            ImportDeclarationSpecifier::ImportSpecifier(it) => v.visit_import_specifier(it),
            ImportDeclarationSpecifier::ImportDefaultSpecifier(it) => {
                v.visit_import_default_specifier(it)
            }
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(it) => {
                v.visit_import_namespace_specifier(it)
            }
        }
    }

    pub fn walk_import_attribute_key<'a, V: Visit<'a>>(v: &mut V, it: &'a ImportAttributeKey<'a>) {
        match it {
            ImportAttributeKey::Identifier(it) => v.visit_identifier_name(it),
            ImportAttributeKey::StringLiteral(it) => v.visit_string_literal(it),
        }
    }

    pub fn walk_export_default_declaration_kind<'a, V: Visit<'a>>(
        v: &mut V,
        it: &'a ExportDefaultDeclarationKind<'a>,
    ) {
        match it {
            ExportDefaultDeclarationKind::FunctionDeclaration(it) => v.visit_function(it),
            ExportDefaultDeclarationKind::ClassDeclaration(it) => v.visit_class(it),
            ExportDefaultDeclarationKind::Expression(it) => v.visit_expression(it),
        }
    }

    pub fn walk_module_export_name<'a, V: Visit<'a>>(v: &mut V, it: &'a ModuleExportName<'a>) {
        match it {
            ModuleExportName::IdentifierName(it) => v.visit_identifier_name(it),
            ModuleExportName::IdentifierReference(it) => v.visit_identifier_reference(it),
            ModuleExportName::StringLiteral(it) => v.visit_string_literal(it),
        }
    }
}
