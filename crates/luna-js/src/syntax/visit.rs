//! A read-only walk of the tree: [`Visit`]'s methods each walk their node's children
//! through the `walk` function of the same name, unless a visitor overrides them.

use super::ast::*;

pub trait Visit<'a>: Sized {
    fn visit_program(&mut self, it: &Program<'a>) {
        walk::walk_program(self, it);
    }
    fn visit_statement(&mut self, it: &Statement<'a>) {
        walk::walk_statement(self, it);
    }
    fn visit_expression(&mut self, it: &Expression<'a>) {
        walk::walk_expression(self, it);
    }
    fn visit_binding_pattern(&mut self, it: &BindingPattern<'a>) {
        walk::walk_binding_pattern(self, it);
    }
    fn visit_assignment_target(&mut self, it: &AssignmentTarget<'a>) {
        walk::walk_assignment_target(self, it);
    }
    fn visit_function(&mut self, it: &Function<'a>) {
        walk::walk_function(self, it);
    }
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        walk::walk_arrow_function_expression(self, it);
    }
    fn visit_class(&mut self, it: &Class<'a>) {
        walk::walk_class(self, it);
    }
    fn visit_property_key(&mut self, it: &PropertyKey<'a>) {
        walk::walk_property_key(self, it);
    }
    fn visit_identifier_reference(&mut self, _: &IdentifierReference<'a>) {}
    fn visit_binding_identifier(&mut self, _: &BindingIdentifier<'a>) {}
    fn visit_private_identifier(&mut self, _: &PrivateIdentifier<'a>) {}
    fn visit_regexp_literal(&mut self, _: &RegExpLiteral<'a>) {}
    fn visit_string_literal(&mut self, _: &StringLiteral<'a>) {}
    fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
        walk::walk_template_literal(self, it);
    }
    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        walk::walk_variable_declaration(self, it);
    }
    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        walk::walk_block_statement(self, it);
    }
}

pub mod walk {
    //! The walks [`Visit`]'s methods make by default.

    use super::super::arena::Box;
    use super::*;

    pub fn walk_program<'a, V: Visit<'a>>(v: &mut V, it: &Program<'a>) {
        for directive in &it.directives {
            v.visit_string_literal(&directive.expression);
        }
        for statement in &it.body {
            v.visit_statement(statement);
        }
    }

    pub fn walk_block_statement<'a, V: Visit<'a>>(v: &mut V, it: &BlockStatement<'a>) {
        for statement in &it.body {
            v.visit_statement(statement);
        }
    }

    pub fn walk_variable_declaration<'a, V: Visit<'a>>(v: &mut V, it: &VariableDeclaration<'a>) {
        for declarator in &it.declarations {
            v.visit_binding_pattern(&declarator.id);
            if let Some(init) = &declarator.init {
                v.visit_expression(init);
            }
        }
    }

    fn walk_declaration<'a, V: Visit<'a>>(v: &mut V, it: &Declaration<'a>) {
        match it {
            Declaration::VariableDeclaration(it) => v.visit_variable_declaration(it),
            Declaration::FunctionDeclaration(it) => v.visit_function(it),
            Declaration::ClassDeclaration(it) => v.visit_class(it),
        }
    }

    fn walk_module_export_name<'a, V: Visit<'a>>(v: &mut V, it: &ModuleExportName<'a>) {
        match it {
            ModuleExportName::IdentifierReference(it) => v.visit_identifier_reference(it),
            ModuleExportName::StringLiteral(it) => v.visit_string_literal(it),
            ModuleExportName::IdentifierName(_) => {}
        }
    }

    fn walk_with_clause<'a, V: Visit<'a>>(v: &mut V, it: &Option<Box<'a, WithClause<'a>>>) {
        for entry in it.iter().flat_map(|it| it.with_entries.iter()) {
            if let ImportAttributeKey::StringLiteral(key) = &entry.key {
                v.visit_string_literal(key);
            }
            v.visit_string_literal(&entry.value);
        }
    }

    pub fn walk_statement<'a, V: Visit<'a>>(v: &mut V, it: &Statement<'a>) {
        match it {
            Statement::BlockStatement(it) => v.visit_block_statement(it),
            Statement::BreakStatement(_)
            | Statement::ContinueStatement(_)
            | Statement::DebuggerStatement(_)
            | Statement::EmptyStatement(_) => {}
            Statement::DoWhileStatement(it) => {
                v.visit_statement(&it.body);
                v.visit_expression(&it.test);
            }
            Statement::ExpressionStatement(it) => v.visit_expression(&it.expression),
            Statement::ForInStatement(it) => {
                walk_for_left(v, &it.left);
                v.visit_expression(&it.right);
                v.visit_statement(&it.body);
            }
            Statement::ForOfStatement(it) => {
                walk_for_left(v, &it.left);
                v.visit_expression(&it.right);
                v.visit_statement(&it.body);
            }
            Statement::ForStatement(it) => {
                match &it.init {
                    Some(ForStatementInit::VariableDeclaration(it)) => {
                        v.visit_variable_declaration(it)
                    }
                    Some(ForStatementInit::Expression(it)) => v.visit_expression(it),
                    None => {}
                }
                if let Some(test) = &it.test {
                    v.visit_expression(test);
                }
                if let Some(update) = &it.update {
                    v.visit_expression(update);
                }
                v.visit_statement(&it.body);
            }
            Statement::IfStatement(it) => {
                v.visit_expression(&it.test);
                v.visit_statement(&it.consequent);
                if let Some(alternate) = &it.alternate {
                    v.visit_statement(alternate);
                }
            }
            Statement::LabeledStatement(it) => v.visit_statement(&it.body),
            Statement::ReturnStatement(it) => {
                if let Some(argument) = &it.argument {
                    v.visit_expression(argument);
                }
            }
            Statement::SwitchStatement(it) => {
                v.visit_expression(&it.discriminant);
                for case in &it.cases {
                    if let Some(test) = &case.test {
                        v.visit_expression(test);
                    }
                    for statement in &case.consequent {
                        v.visit_statement(statement);
                    }
                }
            }
            Statement::ThrowStatement(it) => v.visit_expression(&it.argument),
            Statement::TryStatement(it) => {
                v.visit_block_statement(&it.block);
                if let Some(handler) = &it.handler {
                    if let Some(param) = &handler.param {
                        v.visit_binding_pattern(&param.pattern);
                    }
                    v.visit_block_statement(&handler.body);
                }
                if let Some(finalizer) = &it.finalizer {
                    v.visit_block_statement(finalizer);
                }
            }
            Statement::WhileStatement(it) => {
                v.visit_expression(&it.test);
                v.visit_statement(&it.body);
            }
            Statement::WithStatement(it) => {
                v.visit_expression(&it.object);
                v.visit_statement(&it.body);
            }
            Statement::VariableDeclaration(it) => v.visit_variable_declaration(it),
            Statement::FunctionDeclaration(it) => v.visit_function(it),
            Statement::ClassDeclaration(it) => v.visit_class(it),
            Statement::ImportDeclaration(it) => {
                for specifier in it.specifiers.iter().flat_map(|list| list.iter()) {
                    if let ImportDeclarationSpecifier::ImportSpecifier(it) = specifier {
                        walk_module_export_name(v, &it.imported);
                    }
                    v.visit_binding_identifier(specifier.local());
                }
                v.visit_string_literal(&it.source);
                walk_with_clause(v, &it.with_clause);
            }
            Statement::ExportAllDeclaration(it) => {
                if let Some(exported) = &it.exported {
                    walk_module_export_name(v, exported);
                }
                v.visit_string_literal(&it.source);
                walk_with_clause(v, &it.with_clause);
            }
            Statement::ExportDefaultDeclaration(it) => match &it.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(it) => v.visit_function(it),
                ExportDefaultDeclarationKind::ClassDeclaration(it) => v.visit_class(it),
                ExportDefaultDeclarationKind::Expression(it) => v.visit_expression(it),
            },
            Statement::ExportDeclaration(it) => walk_declaration(v, &it.declaration),
            Statement::ExportNamedDeclaration(it) => {
                for specifier in &it.specifiers {
                    walk_module_export_name(v, &specifier.local);
                    walk_module_export_name(v, &specifier.exported);
                }
            }
            Statement::ExportFromDeclaration(it) => {
                for specifier in &it.specifiers {
                    walk_module_export_name(v, &specifier.local);
                    walk_module_export_name(v, &specifier.exported);
                }
                v.visit_string_literal(&it.source);
                walk_with_clause(v, &it.with_clause);
            }
        }
    }

    fn walk_for_left<'a, V: Visit<'a>>(v: &mut V, it: &ForStatementLeft<'a>) {
        match it {
            ForStatementLeft::VariableDeclaration(it) => v.visit_variable_declaration(it),
            ForStatementLeft::AssignmentTarget(it) => v.visit_assignment_target(it),
        }
    }

    pub fn walk_template_literal<'a, V: Visit<'a>>(v: &mut V, it: &TemplateLiteral<'a>) {
        for expression in &it.expressions {
            v.visit_expression(expression);
        }
    }

    fn walk_arguments<'a, V: Visit<'a>>(v: &mut V, it: &[Argument<'a>]) {
        for argument in it {
            match argument {
                Argument::SpreadElement(it) => v.visit_expression(&it.argument),
                Argument::Expression(it) => v.visit_expression(it),
            }
        }
    }

    pub fn walk_property_key<'a, V: Visit<'a>>(v: &mut V, it: &PropertyKey<'a>) {
        match it {
            PropertyKey::StaticIdentifier(_) => {}
            PropertyKey::PrivateIdentifier(it) => v.visit_private_identifier(it),
            PropertyKey::Expression(it) => v.visit_expression(it),
        }
    }

    pub fn walk_expression<'a, V: Visit<'a>>(v: &mut V, it: &Expression<'a>) {
        match it {
            Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::Super(_)
            | Expression::ThisExpression(_)
            | Expression::ImportMeta(_)
            | Expression::NewTarget(_) => {}
            Expression::RegExpLiteral(it) => v.visit_regexp_literal(it),
            Expression::StringLiteral(it) => v.visit_string_literal(it),
            Expression::TemplateLiteral(it) => v.visit_template_literal(it),
            Expression::Identifier(it) => v.visit_identifier_reference(it),
            Expression::ArrayExpression(it) => {
                for element in &it.elements {
                    match element {
                        ArrayExpressionElement::SpreadElement(it) => {
                            v.visit_expression(&it.argument)
                        }
                        ArrayExpressionElement::Elision(_) => {}
                        ArrayExpressionElement::Expression(it) => v.visit_expression(it),
                    }
                }
            }
            Expression::ArrowFunctionExpression(it) => v.visit_arrow_function_expression(it),
            Expression::AssignmentExpression(it) => {
                v.visit_assignment_target(&it.left);
                v.visit_expression(&it.right);
            }
            Expression::AwaitExpression(it) => v.visit_expression(&it.argument),
            Expression::BinaryExpression(it) => {
                v.visit_expression(&it.left);
                v.visit_expression(&it.right);
            }
            Expression::CallExpression(it) => {
                v.visit_expression(&it.callee);
                walk_arguments(v, &it.arguments);
            }
            Expression::ChainExpression(it) => match &it.expression {
                ChainElement::CallExpression(it) => {
                    v.visit_expression(&it.callee);
                    walk_arguments(v, &it.arguments);
                }
                ChainElement::ComputedMemberExpression(it) => {
                    v.visit_expression(&it.object);
                    v.visit_expression(&it.expression);
                }
                ChainElement::StaticMemberExpression(it) => v.visit_expression(&it.object),
                ChainElement::PrivateFieldExpression(it) => {
                    v.visit_expression(&it.object);
                    v.visit_private_identifier(&it.field);
                }
            },
            Expression::ClassExpression(it) => v.visit_class(it),
            Expression::ConditionalExpression(it) => {
                v.visit_expression(&it.test);
                v.visit_expression(&it.consequent);
                v.visit_expression(&it.alternate);
            }
            Expression::FunctionExpression(it) => v.visit_function(it),
            Expression::ImportExpression(it) => {
                v.visit_expression(&it.source);
                if let Some(options) = &it.options {
                    v.visit_expression(options);
                }
            }
            Expression::LogicalExpression(it) => {
                v.visit_expression(&it.left);
                v.visit_expression(&it.right);
            }
            Expression::NewExpression(it) => {
                v.visit_expression(&it.callee);
                walk_arguments(v, &it.arguments);
            }
            Expression::ObjectExpression(it) => {
                for property in &it.properties {
                    match property {
                        ObjectPropertyKind::ObjectProperty(it) => {
                            v.visit_property_key(&it.key);
                            v.visit_expression(&it.value);
                        }
                        ObjectPropertyKind::SpreadProperty(it) => v.visit_expression(&it.argument),
                    }
                }
            }
            Expression::ParenthesizedExpression(it) => v.visit_expression(&it.expression),
            Expression::SequenceExpression(it) => {
                for expression in &it.expressions {
                    v.visit_expression(expression);
                }
            }
            Expression::TaggedTemplateExpression(it) => {
                v.visit_expression(&it.tag);
                v.visit_template_literal(&it.quasi);
            }
            Expression::UnaryExpression(it) => v.visit_expression(&it.argument),
            Expression::UpdateExpression(it) => walk_simple_target(v, &it.argument),
            Expression::YieldExpression(it) => {
                if let Some(argument) = &it.argument {
                    v.visit_expression(argument);
                }
            }
            Expression::PrivateInExpression(it) => {
                v.visit_private_identifier(&it.left);
                v.visit_expression(&it.right);
            }
            Expression::ComputedMemberExpression(it) => {
                v.visit_expression(&it.object);
                v.visit_expression(&it.expression);
            }
            Expression::StaticMemberExpression(it) => v.visit_expression(&it.object),
            Expression::PrivateFieldExpression(it) => {
                v.visit_expression(&it.object);
                v.visit_private_identifier(&it.field);
            }
        }
    }

    fn walk_simple_target<'a, V: Visit<'a>>(v: &mut V, it: &SimpleAssignmentTarget<'a>) {
        match it {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(it) => {
                v.visit_identifier_reference(it)
            }
            SimpleAssignmentTarget::ComputedMemberExpression(it) => {
                v.visit_expression(&it.object);
                v.visit_expression(&it.expression);
            }
            SimpleAssignmentTarget::StaticMemberExpression(it) => v.visit_expression(&it.object),
            SimpleAssignmentTarget::PrivateFieldExpression(it) => {
                v.visit_expression(&it.object);
                v.visit_private_identifier(&it.field);
            }
            SimpleAssignmentTarget::CallExpression(it) => {
                v.visit_expression(&it.callee);
                walk_arguments(v, &it.arguments);
            }
        }
    }

    pub fn walk_assignment_target<'a, V: Visit<'a>>(v: &mut V, it: &AssignmentTarget<'a>) {
        match it {
            AssignmentTarget::AssignmentTargetIdentifier(it) => v.visit_identifier_reference(it),
            AssignmentTarget::ComputedMemberExpression(it) => {
                v.visit_expression(&it.object);
                v.visit_expression(&it.expression);
            }
            AssignmentTarget::StaticMemberExpression(it) => v.visit_expression(&it.object),
            AssignmentTarget::PrivateFieldExpression(it) => {
                v.visit_expression(&it.object);
                v.visit_private_identifier(&it.field);
            }
            AssignmentTarget::CallExpression(it) => {
                v.visit_expression(&it.callee);
                walk_arguments(v, &it.arguments);
            }
            AssignmentTarget::ArrayAssignmentTarget(it) => {
                for element in it.elements.iter().flatten() {
                    walk_maybe_default(v, element);
                }
                if let Some(rest) = &it.rest {
                    v.visit_assignment_target(&rest.target);
                }
            }
            AssignmentTarget::ObjectAssignmentTarget(it) => {
                for property in &it.properties {
                    match property {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(it) => {
                            v.visit_identifier_reference(&it.binding);
                            if let Some(init) = &it.init {
                                v.visit_expression(init);
                            }
                        }
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(it) => {
                            v.visit_property_key(&it.name);
                            walk_maybe_default(v, &it.binding);
                        }
                    }
                }
                if let Some(rest) = &it.rest {
                    v.visit_assignment_target(&rest.target);
                }
            }
        }
    }

    fn walk_maybe_default<'a, V: Visit<'a>>(v: &mut V, it: &AssignmentTargetMaybeDefault<'a>) {
        match it {
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(it) => {
                v.visit_assignment_target(&it.binding);
                v.visit_expression(&it.init);
            }
            AssignmentTargetMaybeDefault::AssignmentTarget(it) => v.visit_assignment_target(it),
        }
    }

    pub fn walk_binding_pattern<'a, V: Visit<'a>>(v: &mut V, it: &BindingPattern<'a>) {
        match it {
            BindingPattern::BindingIdentifier(it) => v.visit_binding_identifier(it),
            BindingPattern::ObjectPattern(it) => {
                for property in &it.properties {
                    v.visit_property_key(&property.key);
                    v.visit_binding_pattern(&property.value);
                }
                if let Some(rest) = &it.rest {
                    v.visit_binding_pattern(&rest.argument);
                }
            }
            BindingPattern::ArrayPattern(it) => {
                for element in it.elements.iter().flatten() {
                    v.visit_binding_pattern(element);
                }
                if let Some(rest) = &it.rest {
                    v.visit_binding_pattern(&rest.argument);
                }
            }
            BindingPattern::AssignmentPattern(it) => {
                v.visit_binding_pattern(&it.left);
                v.visit_expression(&it.right);
            }
        }
    }

    fn walk_parameters<'a, V: Visit<'a>>(v: &mut V, it: &FormalParameters<'a>) {
        for item in &it.items {
            v.visit_binding_pattern(&item.pattern);
            if let Some(initializer) = &item.initializer {
                v.visit_expression(initializer);
            }
        }
        if let Some(rest) = &it.rest {
            v.visit_binding_pattern(&rest.rest.argument);
        }
    }

    fn walk_body<'a, V: Visit<'a>>(v: &mut V, it: &FunctionBody<'a>) {
        for directive in &it.directives {
            v.visit_string_literal(&directive.expression);
        }
        for statement in &it.statements {
            v.visit_statement(statement);
        }
    }

    pub fn walk_function<'a, V: Visit<'a>>(v: &mut V, it: &Function<'a>) {
        if let Some(id) = &it.id {
            v.visit_binding_identifier(id);
        }
        walk_parameters(v, &it.params);
        if let Some(body) = &it.body {
            walk_body(v, body);
        }
    }

    pub fn walk_arrow_function_expression<'a, V: Visit<'a>>(
        v: &mut V,
        it: &ArrowFunctionExpression<'a>,
    ) {
        walk_parameters(v, &it.params);
        match &it.body {
            ArrowFunctionBody::FunctionBody(it) => walk_body(v, it),
            ArrowFunctionBody::Expression(it) => v.visit_expression(it),
        }
    }

    pub fn walk_class<'a, V: Visit<'a>>(v: &mut V, it: &Class<'a>) {
        if let Some(id) = &it.id {
            v.visit_binding_identifier(id);
        }
        if let Some(heritage) = &it.heritage {
            v.visit_expression(&heritage.expression);
        }
        for element in &it.body.body {
            match element {
                ClassElement::StaticBlock(it) => {
                    for statement in &it.body {
                        v.visit_statement(statement);
                    }
                }
                ClassElement::MethodDefinition(it) => {
                    v.visit_property_key(&it.key);
                    v.visit_function(&it.value);
                }
                ClassElement::PropertyDefinition(it) => {
                    v.visit_property_key(&it.key);
                    if let Some(value) = &it.value {
                        v.visit_expression(value);
                    }
                }
            }
        }
    }
}
