//! Patterns: binding patterns read as such, and the cover grammars' expressions turned into
//! assignment patterns or into binding patterns (an arrow's parameters).

use bumpalo::boxed::Box as ArenaBox;

use super::*;

impl<'a, 'b> Parser<'a, 'b> {
    /// A BindingIdentifier, declared as `what`.
    pub(super) fn binding_identifier(&mut self, what: Declare) -> Result<BindingIdentifier<'a>> {
        let token = self.token();
        if token.kind != Kind::Ident {
            return self.unexpected();
        }
        self.check_binding(&token, what)?;
        self.next()?;
        self.bind_name(token.name, token.span(), what)
    }

    /// Fails when `token` may not be bound as `what`.
    fn check_binding(&mut self, token: &Token<'a>, what: Declare) -> Result<()> {
        self.check_identifier(token, true)?;
        if token.name == "let"
            && matches!(
                what,
                Declare::Let | Declare::Const | Declare::Class | Declare::ClassName
            )
        {
            return self.error_at(token.span(), "a lexical binding may not be named 'let'");
        }
        Ok(())
    }

    /// Declares `name` as `what` and makes its node.
    pub(super) fn bind_name(
        &mut self,
        name: &'a str,
        span: Span,
        what: Declare,
    ) -> Result<BindingIdentifier<'a>> {
        let symbol = self.declare(name, span, what)?;
        Ok(BindingIdentifier {
            span,
            name,
            symbol_id: std::cell::Cell::new(Some(symbol)),
        })
    }

    /// A BindingPattern: an identifier, `[…]` or `{…}`, declared as `what`.
    pub(super) fn binding_pattern(&mut self, what: Declare) -> Result<BindingPattern<'a>> {
        match self.kind() {
            Kind::LBracket => self.array_pattern(what),
            Kind::LBrace => self.object_pattern(what),
            _ => {
                let identifier = self.binding_identifier(what)?;
                Ok(BindingPattern::BindingIdentifier(self.alloc(identifier)?))
            }
        }
    }

    /// A BindingElement: a pattern with an optional default.
    pub(super) fn binding_element(&mut self, what: Declare) -> Result<BindingPattern<'a>> {
        let start = self.start();
        let pattern = self.binding_pattern(what)?;
        if !self.eat(Kind::Eq)? {
            return Ok(pattern);
        }
        self.enter(1)?;
        let right = self.assign(false)?;
        self.leave(1);
        let span = self.span_from(start);
        Ok(BindingPattern::AssignmentPattern(self.alloc(
            AssignmentPattern {
                span,
                left: pattern,
                right,
            },
        )?))
    }

    fn array_pattern(&mut self, what: Declare) -> Result<BindingPattern<'a>> {
        let start = self.start();
        self.next()?;
        self.enter(1)?;
        let mut elements = self.vec();
        let mut rest = None;
        while !self.at(Kind::RBracket) {
            if self.eat(Kind::Comma)? {
                self.push(&mut elements, None)?;
                continue;
            }
            if self.at(Kind::Ellipsis) {
                let rest_start = self.start();
                self.next()?;
                let argument = self.binding_pattern(what)?;
                let span = self.span_from(rest_start);
                rest = Some(self.alloc(BindingRestElement { span, argument })?);
                if !self.at(Kind::RBracket) {
                    return self.error_at(span, "a rest element must be last");
                }
                break;
            }
            let element = self.binding_element(what)?;
            self.push(&mut elements, Some(element))?;
            if !self.at(Kind::RBracket) {
                self.expect(Kind::Comma)?;
            }
        }
        self.next()?;
        self.leave(1);
        let span = self.span_from(start);
        Ok(BindingPattern::ArrayPattern(self.alloc(ArrayPattern {
            span,
            elements,
            rest,
        })?))
    }

    fn object_pattern(&mut self, what: Declare) -> Result<BindingPattern<'a>> {
        let start = self.start();
        self.next()?;
        self.enter(1)?;
        let mut properties = self.vec();
        let mut rest = None;
        while !self.at(Kind::RBrace) {
            let property_start = self.start();
            if self.eat(Kind::Ellipsis)? {
                let identifier = self.binding_identifier(what)?;
                let argument = BindingPattern::BindingIdentifier(self.alloc(identifier)?);
                let span = self.span_from(property_start);
                rest = Some(self.alloc(BindingRestElement { span, argument })?);
                if !self.at(Kind::RBrace) {
                    return self.error_at(span, "a rest element must be last");
                }
                break;
            }
            let key_token = self.token();
            let (key, computed) = self.property_key()?;
            if let PropertyKey::PrivateIdentifier(_) = key {
                return self.error_at(key.span(), "unexpected private name");
            }
            let property = if self.eat(Kind::Colon)? {
                let value = self.binding_element(what)?;
                BindingProperty {
                    span: self.span_from(property_start),
                    key,
                    value,
                    shorthand: false,
                    computed,
                }
            } else {
                if key_token.kind != Kind::Ident || computed {
                    return self.error_at(key_token.span(), "invalid destructuring target");
                }
                self.check_binding(&key_token, what)?;
                let identifier = self.bind_name(key_token.name, key_token.span(), what)?;
                let mut value = BindingPattern::BindingIdentifier(self.alloc(identifier)?);
                if self.eat(Kind::Eq)? {
                    self.enter(1)?;
                    let right = self.assign(false)?;
                    self.leave(1);
                    let span = self.span_from(property_start);
                    value = BindingPattern::AssignmentPattern(self.alloc(AssignmentPattern {
                        span,
                        left: value,
                        right,
                    })?);
                }
                BindingProperty {
                    span: self.span_from(property_start),
                    key,
                    value,
                    shorthand: true,
                    computed: false,
                }
            };
            self.push(&mut properties, property)?;
            if !self.at(Kind::RBrace) {
                self.expect(Kind::Comma)?;
            }
        }
        self.next()?;
        self.leave(1);
        let span = self.span_from(start);
        Ok(BindingPattern::ObjectPattern(self.alloc(
            ObjectPattern {
                span,
                properties,
                rest,
            },
        )?))
    }

    // Expressions turned into assignment patterns.

    /// An object or array literal as the pattern of a destructuring assignment.
    pub(super) fn assignment_pattern(
        &mut self,
        expression: Expression<'a>,
    ) -> Result<AssignmentTarget<'a>> {
        match expression {
            Expression::ArrayExpression(array) => {
                let array = ArenaBox::into_inner(array);
                let rest_with_comma = self.rest_with_comma.contains_key(&array.span.start);
                let mut elements = self.vec();
                let mut rest = None;
                let count = array.elements.len();
                for (index, element) in array.elements.into_iter().enumerate() {
                    if rest.is_some() {
                        return self.error_at(element.span(), "a rest element must be last");
                    }
                    match element {
                        ArrayExpressionElement::Elision(_) => self.push(&mut elements, None)?,
                        ArrayExpressionElement::SpreadElement(spread) => {
                            let spread = ArenaBox::into_inner(spread);
                            if index + 1 != count || rest_with_comma {
                                return self.error_at(spread.span, "a rest element must be last");
                            }
                            let target = self.convert_assignment_target(spread.argument)?;
                            rest = Some(self.alloc(AssignmentTargetRest {
                                span: spread.span,
                                target,
                            })?);
                        }
                        ArrayExpressionElement::Expression(expression) => {
                            let element = self.convert_target_or_default(expression)?;
                            self.push(&mut elements, Some(element))?;
                        }
                    }
                }
                let target = ArrayAssignmentTarget {
                    span: array.span,
                    elements,
                    rest,
                };
                Ok(AssignmentTarget::ArrayAssignmentTarget(self.alloc(target)?))
            }
            Expression::ObjectExpression(object) => {
                let object = ArenaBox::into_inner(object);
                let rest_with_comma = self.rest_with_comma.contains_key(&object.span.start);
                let mut properties = self.vec();
                let mut rest = None;
                let count = object.properties.len();
                for (index, property) in object.properties.into_iter().enumerate() {
                    match property {
                        ObjectPropertyKind::SpreadProperty(spread) => {
                            let spread = ArenaBox::into_inner(spread);
                            if index + 1 != count || rest_with_comma {
                                return self.error_at(spread.span, "a rest element must be last");
                            }
                            let span = spread.argument.span();
                            let target = match self.convert_simple_target(
                                spread.argument,
                                ReferenceFlags::Write,
                                false,
                            )? {
                                Some(target) => target,
                                None => return self.error_at(span, "invalid rest element"),
                            };
                            rest = Some(self.alloc(AssignmentTargetRest {
                                span: spread.span,
                                target,
                            })?);
                        }
                        ObjectPropertyKind::ObjectProperty(property) => {
                            let property = ArenaBox::into_inner(property);
                            if property.kind != PropertyKind::Init || property.method {
                                return self
                                    .error_at(property.span, "invalid destructuring target");
                            }
                            let target = match (property.shorthand, property.value) {
                                (true, Expression::Identifier(identifier)) => {
                                    let binding = self.target_identifier(identifier)?;
                                    AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(
                                        self.alloc(AssignmentTargetPropertyIdentifier {
                                            span: property.span,
                                            binding,
                                            init: None,
                                        })?,
                                    )
                                }
                                (true, Expression::AssignmentExpression(assignment)) => {
                                    let assignment = ArenaBox::into_inner(assignment);
                                    let AssignmentTarget::AssignmentTargetIdentifier(identifier) =
                                        assignment.left
                                    else {
                                        return self.error_at(
                                            property.span,
                                            "invalid destructuring target",
                                        );
                                    };
                                    let binding = ArenaBox::into_inner(identifier);
                                    AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(
                                        self.alloc(AssignmentTargetPropertyIdentifier {
                                            span: property.span,
                                            binding,
                                            init: Some(assignment.right),
                                        })?,
                                    )
                                }
                                (_, value) => {
                                    let binding = self.convert_target_or_default(value)?;
                                    AssignmentTargetProperty::AssignmentTargetPropertyProperty(
                                        self.alloc(AssignmentTargetPropertyProperty {
                                            span: property.span,
                                            name: property.key,
                                            binding,
                                            computed: property.computed,
                                        })?,
                                    )
                                }
                            };
                            self.push(&mut properties, target)?;
                        }
                    }
                }
                let target = ObjectAssignmentTarget {
                    span: object.span,
                    properties,
                    rest,
                };
                Ok(AssignmentTarget::ObjectAssignmentTarget(
                    self.alloc(target)?,
                ))
            }
            other => self.error_at(other.span(), "invalid destructuring target"),
        }
    }

    fn target_identifier(
        &mut self,
        identifier: Box<'a, IdentifierReference<'a>>,
    ) -> Result<IdentifierReference<'a>> {
        if self.strict() && matches!(identifier.name, "eval" | "arguments") {
            return self.error_at(identifier.span, "invalid assignment left-hand side");
        }
        if let Some(id) = identifier.reference_id.get() {
            self.scopes.set_reference_flags(id, ReferenceFlags::Write);
        }
        Ok(ArenaBox::into_inner(identifier))
    }

    /// An element of a pattern: a target, or one with a default.
    fn convert_target_or_default(
        &mut self,
        expression: Expression<'a>,
    ) -> Result<AssignmentTargetMaybeDefault<'a>> {
        match expression {
            Expression::AssignmentExpression(assignment)
                if assignment.operator == AssignmentOperator::Assign =>
            {
                let assignment = ArenaBox::into_inner(assignment);
                if let AssignmentTarget::CallExpression(call) = &assignment.left {
                    return self.error_at(call.span, "invalid destructuring target");
                }
                let with_default = AssignmentTargetWithDefault {
                    span: assignment.span,
                    binding: assignment.left,
                    init: assignment.right,
                };
                Ok(AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(
                    self.alloc(with_default)?,
                ))
            }
            other => Ok(AssignmentTargetMaybeDefault::AssignmentTarget(
                self.convert_assignment_target(other)?,
            )),
        }
    }

    /// A target inside a pattern: a nested pattern, or a simple target.
    pub(super) fn convert_assignment_target(
        &mut self,
        expression: Expression<'a>,
    ) -> Result<AssignmentTarget<'a>> {
        match expression {
            Expression::ObjectExpression(_) | Expression::ArrayExpression(_) => {
                self.assignment_pattern(expression)
            }
            other => {
                let span = other.span();
                match self.convert_simple_target(other, ReferenceFlags::Write, false)? {
                    Some(target) => Ok(target),
                    None => self.error_at(span, "invalid destructuring target"),
                }
            }
        }
    }

    // Expressions turned into binding patterns: an arrow's parameters.

    /// An expression the cover read as an arrow's parameter, declared in the current scope.
    pub(super) fn convert_binding_pattern(
        &mut self,
        expression: Expression<'a>,
    ) -> Result<BindingPattern<'a>> {
        match expression {
            Expression::Identifier(identifier) => {
                let identifier = ArenaBox::into_inner(identifier);
                self.binding_from_reference(identifier)
            }
            Expression::AssignmentExpression(assignment)
                if assignment.operator == AssignmentOperator::Assign =>
            {
                let assignment = ArenaBox::into_inner(assignment);
                let left = self.target_to_binding(assignment.left)?;
                Ok(BindingPattern::AssignmentPattern(self.alloc(
                    AssignmentPattern {
                        span: assignment.span,
                        left,
                        right: assignment.right,
                    },
                )?))
            }
            Expression::ObjectExpression(_) | Expression::ArrayExpression(_) => {
                let target = self.assignment_pattern(expression)?;
                self.target_to_binding(target)
            }
            other => self.error_at(other.span(), "invalid arrow function parameter"),
        }
    }

    fn binding_from_reference(
        &mut self,
        identifier: IdentifierReference<'a>,
    ) -> Result<BindingPattern<'a>> {
        if let Some(id) = identifier.reference_id.get() {
            self.scopes.remove_reference(id);
        }
        let token = Token {
            name: identifier.name,
            start: identifier.span.start,
            end: identifier.span.end,
            ..self.token()
        };
        self.check_identifier(&token, true)?;
        let binding = self.bind_name(identifier.name, identifier.span, Declare::Parameter)?;
        Ok(BindingPattern::BindingIdentifier(self.alloc(binding)?))
    }

    /// An assignment target, made of the cover's expressions, as a binding pattern.
    fn target_to_binding(&mut self, target: AssignmentTarget<'a>) -> Result<BindingPattern<'a>> {
        match target {
            AssignmentTarget::AssignmentTargetIdentifier(identifier) => {
                let identifier = ArenaBox::into_inner(identifier);
                if self
                    .parenthesized_targets
                    .contains_key(&identifier.span.start)
                {
                    return self.error_at(identifier.span, "invalid arrow function parameter");
                }
                self.binding_from_reference(identifier)
            }
            AssignmentTarget::ArrayAssignmentTarget(array) => {
                let array = ArenaBox::into_inner(array);
                let mut elements = self.vec();
                for element in array.elements {
                    let element = match element {
                        None => None,
                        Some(element) => Some(self.maybe_default_to_binding(element)?),
                    };
                    self.push(&mut elements, element)?;
                }
                let rest = match array.rest {
                    None => None,
                    Some(rest) => {
                        let rest = ArenaBox::into_inner(rest);
                        let argument = self.target_to_binding(rest.target)?;
                        Some(self.alloc(BindingRestElement {
                            span: rest.span,
                            argument,
                        })?)
                    }
                };
                Ok(BindingPattern::ArrayPattern(self.alloc(ArrayPattern {
                    span: array.span,
                    elements,
                    rest,
                })?))
            }
            AssignmentTarget::ObjectAssignmentTarget(object) => {
                let object = ArenaBox::into_inner(object);
                let mut properties = self.vec();
                for property in object.properties {
                    let property = match property {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(property) => {
                            let property = ArenaBox::into_inner(property);
                            let name_span = property.binding.span;
                            let name = property.binding.name;
                            let mut value = self.binding_from_reference(property.binding)?;
                            if let Some(init) = property.init {
                                value = BindingPattern::AssignmentPattern(self.alloc(
                                    AssignmentPattern {
                                        span: property.span,
                                        left: value,
                                        right: init,
                                    },
                                )?);
                            }
                            let key = IdentifierName {
                                span: name_span,
                                name,
                            };
                            BindingProperty {
                                span: property.span,
                                key: PropertyKey::StaticIdentifier(self.alloc(key)?),
                                value,
                                shorthand: true,
                                computed: false,
                            }
                        }
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                            let property = ArenaBox::into_inner(property);
                            let value = self.maybe_default_to_binding(property.binding)?;
                            BindingProperty {
                                span: property.span,
                                key: property.name,
                                value,
                                shorthand: false,
                                computed: property.computed,
                            }
                        }
                    };
                    self.push(&mut properties, property)?;
                }
                let rest = match object.rest {
                    None => None,
                    Some(rest) => {
                        let rest = ArenaBox::into_inner(rest);
                        let argument = self.target_to_binding(rest.target)?;
                        if !matches!(argument, BindingPattern::BindingIdentifier(_)) {
                            return self.error_at(rest.span, "invalid rest element");
                        }
                        Some(self.alloc(BindingRestElement {
                            span: rest.span,
                            argument,
                        })?)
                    }
                };
                Ok(BindingPattern::ObjectPattern(self.alloc(
                    ObjectPattern {
                        span: object.span,
                        properties,
                        rest,
                    },
                )?))
            }
            other => self.error_at(other.span(), "invalid arrow function parameter"),
        }
    }

    fn maybe_default_to_binding(
        &mut self,
        element: AssignmentTargetMaybeDefault<'a>,
    ) -> Result<BindingPattern<'a>> {
        match element {
            AssignmentTargetMaybeDefault::AssignmentTarget(target) => {
                self.target_to_binding(target)
            }
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(with_default) => {
                let with_default = ArenaBox::into_inner(with_default);
                let left = self.target_to_binding(with_default.binding)?;
                Ok(BindingPattern::AssignmentPattern(self.alloc(
                    AssignmentPattern {
                        span: with_default.span,
                        left,
                        right: with_default.init,
                    },
                )?))
            }
        }
    }
}
