//! Expressions: assignment, conditional, binary by precedence, unary, update, member and
//! call chains, and the primary expressions.

use super::*;

/// The precedence of a binary operator: higher binds tighter. `??` and `||` share one, so
/// that mixing them without parentheses is found when the second is read.
pub(super) fn binary_precedence(kind: Kind) -> Option<u8> {
    Some(match kind {
        Kind::QuestionQuestion | Kind::PipePipe => 1,
        Kind::AmpAmp => 2,
        Kind::Pipe => 3,
        Kind::Caret => 4,
        Kind::Amp => 5,
        Kind::EqEq | Kind::NotEq | Kind::EqEqEq | Kind::NotEqEq => 6,
        Kind::Lt | Kind::Gt | Kind::LtEq | Kind::GtEq | Kind::Instanceof | Kind::In => 7,
        Kind::Shl | Kind::Shr | Kind::UShr => 8,
        Kind::Plus | Kind::Minus => 9,
        Kind::Star | Kind::Slash | Kind::Percent => 10,
        Kind::StarStar => 11,
        _ => return None,
    })
}

fn binary_operator(kind: Kind) -> BinaryOperator {
    match kind {
        Kind::EqEq => BinaryOperator::Equality,
        Kind::NotEq => BinaryOperator::Inequality,
        Kind::EqEqEq => BinaryOperator::StrictEquality,
        Kind::NotEqEq => BinaryOperator::StrictInequality,
        Kind::Lt => BinaryOperator::LessThan,
        Kind::LtEq => BinaryOperator::LessEqualThan,
        Kind::Gt => BinaryOperator::GreaterThan,
        Kind::GtEq => BinaryOperator::GreaterEqualThan,
        Kind::Plus => BinaryOperator::Addition,
        Kind::Minus => BinaryOperator::Subtraction,
        Kind::Star => BinaryOperator::Multiplication,
        Kind::Slash => BinaryOperator::Division,
        Kind::Percent => BinaryOperator::Remainder,
        Kind::StarStar => BinaryOperator::Exponential,
        Kind::Shl => BinaryOperator::ShiftLeft,
        Kind::Shr => BinaryOperator::ShiftRight,
        Kind::UShr => BinaryOperator::ShiftRightZeroFill,
        Kind::Pipe => BinaryOperator::BitwiseOR,
        Kind::Caret => BinaryOperator::BitwiseXOR,
        Kind::Amp => BinaryOperator::BitwiseAnd,
        Kind::In => BinaryOperator::In,
        _ => BinaryOperator::Instanceof,
    }
}

fn assignment_operator(kind: Kind) -> AssignmentOperator {
    match kind {
        Kind::Eq => AssignmentOperator::Assign,
        Kind::PlusEq => AssignmentOperator::Addition,
        Kind::MinusEq => AssignmentOperator::Subtraction,
        Kind::StarEq => AssignmentOperator::Multiplication,
        Kind::SlashEq => AssignmentOperator::Division,
        Kind::PercentEq => AssignmentOperator::Remainder,
        Kind::StarStarEq => AssignmentOperator::Exponential,
        Kind::ShlEq => AssignmentOperator::ShiftLeft,
        Kind::ShrEq => AssignmentOperator::ShiftRight,
        Kind::UShrEq => AssignmentOperator::ShiftRightZeroFill,
        Kind::PipeEq => AssignmentOperator::BitwiseOR,
        Kind::CaretEq => AssignmentOperator::BitwiseXOR,
        Kind::AmpEq => AssignmentOperator::BitwiseAnd,
        Kind::PipePipeEq => AssignmentOperator::LogicalOr,
        Kind::AmpAmpEq => AssignmentOperator::LogicalAnd,
        _ => AssignmentOperator::LogicalNullish,
    }
}

/// The words strict code reserves beyond the reserved words.
pub(super) fn is_strict_reserved(name: &str) -> bool {
    matches!(
        name,
        "implements"
            | "interface"
            | "let"
            | "package"
            | "private"
            | "protected"
            | "public"
            | "static"
            | "yield"
    )
}

/// Whether a token can start an expression, for `yield`'s optional operand.
fn starts_expression(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Ident
            | Kind::PrivateName
            | Kind::Number
            | Kind::BigInt
            | Kind::String
            | Kind::Template
            | Kind::LParen
            | Kind::LBracket
            | Kind::LBrace
            | Kind::Plus
            | Kind::Minus
            | Kind::Bang
            | Kind::Tilde
            | Kind::PlusPlus
            | Kind::MinusMinus
            | Kind::Slash
            | Kind::SlashEq
            | Kind::This
            | Kind::Function
            | Kind::Class
            | Kind::New
            | Kind::Typeof
            | Kind::Void
            | Kind::Delete
            | Kind::Super
            | Kind::Import
            | Kind::Null
            | Kind::True
            | Kind::False
    )
}

impl<'a, 'b> Parser<'a, 'b> {
    /// Expression: assignments separated by commas.
    pub(super) fn expression(&mut self, no_in: bool) -> Result<Expression<'a>> {
        let start = self.start();
        let first = self.assign(no_in)?;
        if !self.at(Kind::Comma) {
            return Ok(first);
        }
        self.sequence(start, first, no_in)
    }

    /// The rest of a comma list after its first item, out of the recursion's frames.
    #[inline(never)]
    fn sequence(
        &mut self,
        start: u32,
        first: Expression<'a>,
        no_in: bool,
    ) -> Result<Expression<'a>> {
        let mut expressions = self.vec();
        self.push(&mut expressions, first)?;
        while self.eat(Kind::Comma)? {
            let next = self.assign(no_in)?;
            self.push(&mut expressions, next)?;
        }
        let span = self.span_from(start);
        Ok(Expression::SequenceExpression(
            self.alloc(SequenceExpression { span, expressions })?,
        ))
    }

    /// AssignmentExpression, refusing what is valid only as a pattern.
    pub(super) fn assign(&mut self, no_in: bool) -> Result<Expression<'a>> {
        let outer = std::mem::take(&mut self.cover);
        let expression = self.assign_inner(no_in)?;
        if let Some((span, message)) = self.cover.first() {
            return self.error_at(span, message);
        }
        self.cover = outer;
        Ok(expression)
    }

    /// AssignmentExpression that may still become a pattern or parameters: what is valid
    /// only as one stays pending.
    pub(super) fn assign_cover(&mut self, no_in: bool) -> Result<Expression<'a>> {
        let outer = std::mem::take(&mut self.cover);
        let expression = self.assign_inner(no_in)?;
        self.cover.merge(outer);
        Ok(expression)
    }

    #[inline(always)]
    fn assign_inner(&mut self, no_in: bool) -> Result<Expression<'a>> {
        let start = self.start();
        if self.scope.r#yield && self.at(Kind::Ident) && self.token().name == "yield" {
            return self.yield_expression(no_in);
        }
        let outer_start = self.assign_start;
        self.assign_start = start;
        let left = self.conditional(no_in);
        self.assign_start = outer_start;
        let left = left?;
        let kind = self.kind();
        if !kind.is_assign() || is_bare_arrow(&left) {
            return Ok(left);
        }
        self.assignment(start, left, no_in)
    }

    /// An assignment after its left-hand side, out of the recursion's frames.
    #[inline(never)]
    fn assignment(
        &mut self,
        start: u32,
        left: Expression<'a>,
        no_in: bool,
    ) -> Result<Expression<'a>> {
        let kind = self.kind();
        let operator = assignment_operator(kind);
        let target = match (kind, &left) {
            (Kind::Eq, Expression::ObjectExpression(_) | Expression::ArrayExpression(_)) => {
                let target = self.assignment_pattern(left)?;
                self.cover = Cover::default();
                target
            }
            _ => self.simple_target(left, operator)?,
        };
        self.next()?;
        self.enter(1)?;
        let right = self.assign(no_in)?;
        self.leave(1);
        let span = self.span_from(start);
        let assignment = AssignmentExpression {
            span,
            operator,
            left: target,
            right,
        };
        Ok(Expression::AssignmentExpression(self.alloc(assignment)?))
    }

    /// A simple assignment target from an expression: an identifier, a member, or in
    /// sloppy code a call (Annex B), inside any parentheses.
    pub(super) fn simple_target(
        &mut self,
        expression: Expression<'a>,
        operator: AssignmentOperator,
    ) -> Result<AssignmentTarget<'a>> {
        let span = expression.span();
        let flags = match operator {
            AssignmentOperator::Assign => ReferenceFlags::Write,
            _ => ReferenceFlags::Read | ReferenceFlags::Write,
        };
        match self.convert_simple_target(expression, flags, !operator.is_logical())? {
            Some(target) => Ok(target),
            None => self.error_at(span, "invalid assignment left-hand side"),
        }
    }

    /// `expression` as a simple target, `None` when it is none; a call is one in sloppy
    /// code when `call` allows it.
    pub(super) fn convert_simple_target(
        &mut self,
        expression: Expression<'a>,
        flags: ReferenceFlags,
        call: bool,
    ) -> Result<Option<AssignmentTarget<'a>>> {
        Ok(Some(match expression {
            Expression::Identifier(identifier) => {
                if self.strict() && matches!(identifier.name, "eval" | "arguments") {
                    return self.error_at(identifier.span, "invalid assignment left-hand side");
                }
                if let Some(id) = identifier.reference_id.get() {
                    self.scopes.set_reference_flags(id, flags);
                }
                AssignmentTarget::AssignmentTargetIdentifier(identifier)
            }
            Expression::StaticMemberExpression(member) => {
                AssignmentTarget::StaticMemberExpression(member)
            }
            Expression::ComputedMemberExpression(member) => {
                AssignmentTarget::ComputedMemberExpression(member)
            }
            Expression::PrivateFieldExpression(member) => {
                AssignmentTarget::PrivateFieldExpression(member)
            }
            Expression::CallExpression(call_expression) if call && !self.strict() => {
                AssignmentTarget::CallExpression(call_expression)
            }
            Expression::ParenthesizedExpression(parenthesized) => {
                let inner = bumpalo::boxed::Box::into_inner(parenthesized).expression;
                let target = match inner {
                    Expression::ObjectExpression(_) | Expression::ArrayExpression(_) => None,
                    inner => self.convert_simple_target(inner, flags, call)?,
                };
                if let Some(AssignmentTarget::AssignmentTargetIdentifier(identifier)) = &target {
                    let start = identifier.span.start;
                    Self::remember(self.budget, &mut self.parenthesized_targets, start, ())?;
                }
                return Ok(target);
            }
            _ => return Ok(None),
        }))
    }

    fn yield_expression(&mut self, no_in: bool) -> Result<Expression<'a>> {
        let token = self.token();
        if token.escaped {
            return self.error_at(token.span(), "keyword must not contain escaped characters");
        }
        if self.scope.in_parameters {
            return self.error_at(token.span(), "yield is not allowed in the parameters");
        }
        self.yield_or_await = self.yield_or_await.or(Some(token.span()));
        self.next()?;
        let mut delegate = false;
        let mut argument = None;
        let next = self.token();
        if !next.newline_before {
            if self.eat(Kind::Star)? {
                delegate = true;
            }
            if delegate || starts_expression(self.kind()) {
                self.enter(1)?;
                argument = Some(self.assign(no_in)?);
                self.leave(1);
            }
        }
        let span = self.span_from(token.start);
        Ok(Expression::YieldExpression(self.alloc(
            YieldExpression {
                span,
                delegate,
                argument,
            },
        )?))
    }

    fn conditional(&mut self, no_in: bool) -> Result<Expression<'a>> {
        let start = self.start();
        let test = self.binary(0, no_in)?;
        if !self.at(Kind::Question) || is_bare_arrow(&test) {
            return Ok(test);
        }
        self.conditional_rest(start, test, no_in)
    }

    /// `? a : b` after the test, out of the recursion's frames.
    #[inline(never)]
    fn conditional_rest(
        &mut self,
        start: u32,
        test: Expression<'a>,
        no_in: bool,
    ) -> Result<Expression<'a>> {
        self.next()?;
        self.enter(1)?;
        let consequent = self.assign(false)?;
        self.expect(Kind::Colon)?;
        let alternate = self.assign(no_in)?;
        self.leave(1);
        let span = self.span_from(start);
        Ok(Expression::ConditionalExpression(self.alloc(
            ConditionalExpression {
                span,
                test,
                consequent,
                alternate,
            },
        )?))
    }

    /// The binary operators of precedence above `min`, by precedence climbing: a chain of
    /// one level is a loop, each wrap counted while the chain is open.
    fn binary(&mut self, min: u8, no_in: bool) -> Result<Expression<'a>> {
        let start = self.start();
        let mut left = match self.at(Kind::PrivateName) {
            true if !no_in => self.private_in(min)?,
            true => return self.error_at(self.token().span(), "unexpected private name"),
            false => self.unary()?,
        };
        let mut wraps = 0;
        let result = loop {
            let kind = self.kind();
            let Some(precedence) = binary_precedence(kind) else {
                break Ok(left);
            };
            if precedence <= min || (kind == Kind::In && no_in) || is_bare_arrow(&left) {
                break Ok(left);
            }
            if kind == Kind::StarStar
                && matches!(
                    left,
                    Expression::UnaryExpression(_) | Expression::AwaitExpression(_)
                )
            {
                break self.error_at(
                    left.span(),
                    "unparenthesized unary expression can't appear on the left-hand side of '**'",
                );
            }
            if let Err(error) = self.enter(1) {
                break Err(error);
            }
            wraps += 1;
            if let Err(error) = self.next() {
                break Err(error);
            }
            // `**` is right-associative; the others left.
            let right_min = match kind {
                Kind::StarStar => precedence - 1,
                _ => precedence,
            };
            let right = match self.binary(right_min, no_in) {
                Ok(right) => right,
                Err(error) => break Err(error),
            };
            let made = self.binary_node(kind, start, left, right);
            left = match made {
                Ok(made) => made,
                Err(error) => break Err(error),
            };
        };
        self.leave(wraps);
        result
    }

    /// The node of one binary operator, out of the recursion's frames.
    #[inline(never)]
    fn binary_node(
        &mut self,
        kind: Kind,
        start: u32,
        left: Expression<'a>,
        right: Expression<'a>,
    ) -> Result<Expression<'a>> {
        let span = self.span_from(start);
        let operator = match kind {
            Kind::AmpAmp => LogicalOperator::And,
            Kind::PipePipe => LogicalOperator::Or,
            Kind::QuestionQuestion => LogicalOperator::Coalesce,
            _ => {
                let operator = binary_operator(kind);
                let binary = BinaryExpression {
                    span,
                    left,
                    operator,
                    right,
                };
                return Ok(Expression::BinaryExpression(self.alloc(binary)?));
            }
        };
        let coalesce = operator == LogicalOperator::Coalesce;
        let mixes = |expression: &Expression| match expression {
            Expression::LogicalExpression(logical) => {
                (logical.operator == LogicalOperator::Coalesce) != coalesce
            }
            _ => false,
        };
        if mixes(&left) || mixes(&right) {
            return self.error_at(span, "cannot mix ?? with && or || without parentheses");
        }
        let logical = LogicalExpression {
            span,
            left,
            operator,
            right,
        };
        Ok(Expression::LogicalExpression(self.alloc(logical)?))
    }

    /// `#x in object`.
    fn private_in(&mut self, min: u8) -> Result<Expression<'a>> {
        let token = self.token();
        let in_precedence = 7;
        let left = self.private_identifier()?;
        if !self.at(Kind::In) || min >= in_precedence {
            return self.error_at(token.span(), "unexpected private name");
        }
        self.next()?;
        self.enter(1)?;
        let right = self.binary(in_precedence, false)?;
        self.leave(1);
        let span = self.span_from(token.start);
        Ok(Expression::PrivateInExpression(
            self.alloc(PrivateInExpression { span, left, right })?,
        ))
    }

    /// A private name, recorded for its class to check.
    pub(super) fn private_identifier(&mut self) -> Result<PrivateIdentifier<'a>> {
        let token = self.token();
        let span = token.span();
        match self.classes.last_mut() {
            Some(class) => self
                .arena
                .push(self.budget, &mut class.referred, (token.name, span))?,
            None => {
                let allowed = self.context.private.is_some_and(|has| has(token.name));
                if !allowed {
                    let message = format!("undefined private field '#{}'", shorten(token.name));
                    return self.error_at(span, message);
                }
            }
        }
        self.next()?;
        Ok(PrivateIdentifier {
            span,
            name: token.name,
        })
    }

    fn unary(&mut self) -> Result<Expression<'a>> {
        let token = self.token();
        let start = token.start;
        let operator = match token.kind {
            Kind::Bang => UnaryOperator::LogicalNot,
            Kind::Tilde => UnaryOperator::BitwiseNot,
            Kind::Plus => UnaryOperator::UnaryPlus,
            Kind::Minus => UnaryOperator::UnaryNegation,
            Kind::Typeof => UnaryOperator::Typeof,
            Kind::Void => UnaryOperator::Void,
            Kind::Delete => UnaryOperator::Delete,
            Kind::PlusPlus | Kind::MinusMinus => {
                self.next()?;
                self.enter(1)?;
                let argument = self.unary()?;
                self.leave(1);
                let span = self.span_from(start);
                let operator = match token.kind {
                    Kind::PlusPlus => UpdateOperator::Increment,
                    _ => UpdateOperator::Decrement,
                };
                return self.update(span, operator, true, argument);
            }
            Kind::Ident
                if token.name == "await" && (self.scope.r#await || self.scope.await_reserved) =>
            {
                return self.await_expression();
            }
            _ => return self.postfix(),
        };
        self.next()?;
        self.enter(1)?;
        let argument = self.unary()?;
        self.leave(1);
        let span = self.span_from(start);
        if operator == UnaryOperator::Delete {
            let target = argument.without_parentheses();
            if self.strict() && matches!(target, Expression::Identifier(_)) {
                return self.error_at(span, "cannot delete a direct reference in strict mode");
            }
            if is_private_member(target) {
                return self.error_at(span, "private fields cannot be deleted");
            }
        }
        Ok(Expression::UnaryExpression(self.alloc(
            UnaryExpression {
                span,
                operator,
                argument,
            },
        )?))
    }

    fn await_expression(&mut self) -> Result<Expression<'a>> {
        let token = self.token();
        if token.escaped {
            return self.error_at(token.span(), "keyword must not contain escaped characters");
        }
        if !self.scope.r#await || self.scope.in_parameters {
            return self.error_at(token.span(), "await is not allowed here");
        }
        self.yield_or_await = self.yield_or_await.or(Some(token.span()));
        self.next()?;
        self.enter(1)?;
        let argument = self.unary()?;
        self.leave(1);
        let span = self.span_from(token.start);
        Ok(Expression::AwaitExpression(
            self.alloc(AwaitExpression { span, argument })?,
        ))
    }

    fn update(
        &mut self,
        span: Span,
        operator: UpdateOperator,
        prefix: bool,
        argument: Expression<'a>,
    ) -> Result<Expression<'a>> {
        let flags = ReferenceFlags::Read | ReferenceFlags::Write;
        let argument_span = argument.span();
        let target = match self.convert_simple_target(argument, flags, true)? {
            Some(AssignmentTarget::AssignmentTargetIdentifier(it)) => {
                SimpleAssignmentTarget::AssignmentTargetIdentifier(it)
            }
            Some(AssignmentTarget::StaticMemberExpression(it)) => {
                SimpleAssignmentTarget::StaticMemberExpression(it)
            }
            Some(AssignmentTarget::ComputedMemberExpression(it)) => {
                SimpleAssignmentTarget::ComputedMemberExpression(it)
            }
            Some(AssignmentTarget::PrivateFieldExpression(it)) => {
                SimpleAssignmentTarget::PrivateFieldExpression(it)
            }
            Some(AssignmentTarget::CallExpression(it)) => {
                SimpleAssignmentTarget::CallExpression(it)
            }
            _ => return self.error_at(argument_span, "invalid increment/decrement operand"),
        };
        Ok(Expression::UpdateExpression(self.alloc(
            UpdateExpression {
                span,
                operator,
                prefix,
                argument: target,
            },
        )?))
    }

    fn postfix(&mut self) -> Result<Expression<'a>> {
        let start = self.start();
        let expression = self.left_hand_side()?;
        let token = self.token();
        if matches!(token.kind, Kind::PlusPlus | Kind::MinusMinus)
            && !token.newline_before
            && !is_bare_arrow(&expression)
        {
            self.next()?;
            let span = self.span_from(start);
            let operator = match token.kind {
                Kind::PlusPlus => UpdateOperator::Increment,
                _ => UpdateOperator::Decrement,
            };
            return self.update(span, operator, false, expression);
        }
        Ok(expression)
    }

    /// LeftHandSideExpression: `new`, `super`, `import`, or a primary, and the chain of
    /// members, calls and tagged templates after it.
    #[inline(always)]
    pub(super) fn left_hand_side(&mut self) -> Result<Expression<'a>> {
        let start = self.start();
        let expression = match self.kind() {
            Kind::New => self.new_expression()?,
            Kind::Super => self.super_expression()?,
            Kind::Import => self.import_expression()?,
            _ => self.primary()?,
        };
        if is_bare_arrow(&expression) {
            return Ok(expression);
        }
        self.chain(start, expression, true)
    }

    /// The members, calls and tagged templates after `expression`; calls only when `calls`
    /// (not in `new`'s callee). An optional chain is wrapped in its `ChainExpression`.
    fn chain(
        &mut self,
        start: u32,
        expression: Expression<'a>,
        calls: bool,
    ) -> Result<Expression<'a>> {
        let mut expression = expression;
        let mut wraps = 0;
        let mut optional_chain = false;
        let result = loop {
            let kind = self.kind();
            let wraps_now = match kind {
                Kind::Dot | Kind::LBracket | Kind::Template => true,
                Kind::QuestionDot => true,
                Kind::LParen => calls,
                _ => false,
            };
            if !wraps_now {
                break Ok(());
            }
            // An optional link takes the compile a frame more than another.
            let units = match kind {
                Kind::QuestionDot => OPTIONAL_UNITS,
                _ => 1,
            };
            if let Err(error) = self.enter(units) {
                break Err(error);
            }
            wraps += units;
            let step = match kind {
                Kind::LParen => (self.arguments())
                    .and_then(|arguments| self.call_node(start, expression, arguments, false)),
                _ => self.chain_step(start, expression, calls, &mut optional_chain),
            };
            expression = match step {
                Ok(next) => next,
                Err(error) => {
                    self.leave(wraps);
                    return Err(error);
                }
            };
        };
        self.leave(wraps);
        result?;
        match optional_chain {
            true => self.chain_expression(start, expression),
            false => Ok(expression),
        }
    }

    /// An optional chain's `ChainExpression`, out of the recursion's frames.
    #[inline(never)]
    fn chain_expression(
        &mut self,
        start: u32,
        expression: Expression<'a>,
    ) -> Result<Expression<'a>> {
        let span = self.span_from(start);
        let element = match expression {
            Expression::CallExpression(it) => ChainElement::CallExpression(it),
            Expression::StaticMemberExpression(it) => ChainElement::StaticMemberExpression(it),
            Expression::ComputedMemberExpression(it) => ChainElement::ComputedMemberExpression(it),
            Expression::PrivateFieldExpression(it) => ChainElement::PrivateFieldExpression(it),
            other => return self.error_at(other.span(), "invalid optional chain"),
        };
        let chain = ChainExpression {
            span,
            expression: element,
        };
        Ok(Expression::ChainExpression(self.alloc(chain)?))
    }

    #[inline(never)]
    fn chain_step(
        &mut self,
        start: u32,
        object: Expression<'a>,
        calls: bool,
        optional_chain: &mut bool,
    ) -> Result<Expression<'a>> {
        let kind = self.kind();
        let mut optional = false;
        if kind == Kind::QuestionDot {
            if !calls {
                return self.error_at(
                    self.token().span(),
                    "invalid optional chain from new expression",
                );
            }
            self.next()?;
            optional = true;
            *optional_chain = true;
            match self.kind() {
                Kind::LParen => return self.call(start, object, true),
                Kind::LBracket => {}
                Kind::Template => {
                    return self.error_at(
                        self.token().span(),
                        "invalid tagged template on optional chain",
                    );
                }
                _ => return self.member_name(start, object, true),
            }
        }
        match self.kind() {
            Kind::Dot => {
                self.next()?;
                self.member_name(start, object, false)
            }
            Kind::LBracket => {
                self.next()?;
                let expression = self.expression(false)?;
                self.expect(Kind::RBracket)?;
                let span = self.span_from(start);
                Ok(Expression::ComputedMemberExpression(self.alloc(
                    ComputedMemberExpression {
                        span,
                        object,
                        expression,
                        optional,
                    },
                )?))
            }
            Kind::Template => {
                if *optional_chain {
                    return self.error_at(
                        self.token().span(),
                        "invalid tagged template on optional chain",
                    );
                }
                let quasi = self.template(true)?;
                let span = self.span_from(start);
                Ok(Expression::TaggedTemplateExpression(self.alloc(
                    TaggedTemplateExpression {
                        span,
                        tag: object,
                        quasi,
                    },
                )?))
            }
            _ => self.call(start, object, false),
        }
    }

    /// `.name` or `.#name` after the dot.
    fn member_name(
        &mut self,
        start: u32,
        object: Expression<'a>,
        optional: bool,
    ) -> Result<Expression<'a>> {
        let token = self.token();
        if token.kind == Kind::PrivateName {
            if matches!(object, Expression::Super(_)) {
                return self.error_at(token.span(), "unexpected private name after super");
            }
            let field = self.private_identifier()?;
            let span = self.span_from(start);
            return Ok(Expression::PrivateFieldExpression(self.alloc(
                PrivateFieldExpression {
                    span,
                    object,
                    field,
                    optional,
                },
            )?));
        }
        let property = self.identifier_name()?;
        let span = self.span_from(start);
        Ok(Expression::StaticMemberExpression(self.alloc(
            StaticMemberExpression {
                span,
                object,
                property,
                optional,
            },
        )?))
    }

    /// Any identifier, reserved words included.
    pub(super) fn identifier_name(&mut self) -> Result<IdentifierName<'a>> {
        let token = self.token();
        if token.kind != Kind::Ident && !token.kind.is_keyword() {
            return self.unexpected();
        }
        let name = match token.kind {
            Kind::Ident => token.name,
            _ => std::str::from_utf8(&self.lex.text()[token.start as usize..token.end as usize])
                .unwrap_or_default(),
        };
        self.next()?;
        Ok(IdentifierName {
            span: token.span(),
            name,
        })
    }

    #[inline(never)]
    fn call(
        &mut self,
        start: u32,
        callee: Expression<'a>,
        optional: bool,
    ) -> Result<Expression<'a>> {
        let arguments = self.arguments()?;
        self.call_node(start, callee, arguments, optional)
    }

    /// A call's node, out of the recursion's frames.
    #[inline(never)]
    fn call_node(
        &mut self,
        start: u32,
        callee: Expression<'a>,
        arguments: Vec<'a, Argument<'a>>,
        optional: bool,
    ) -> Result<Expression<'a>> {
        let span = self.span_from(start);
        if !optional
            && let Expression::Identifier(identifier) = callee.without_parentheses()
            && identifier.name == "eval"
        {
            self.scopes.direct_eval(self.arena, self.budget, start)?;
        }
        let call = CallExpression {
            span,
            callee,
            arguments,
            optional,
        };
        Ok(Expression::CallExpression(self.alloc(call)?))
    }

    /// `( arguments )`.
    pub(super) fn arguments(&mut self) -> Result<Vec<'a, Argument<'a>>> {
        self.expect(Kind::LParen)?;
        let mut arguments = self.vec();
        while !self.at(Kind::RParen) {
            let argument = self.argument(false)?;
            self.push(&mut arguments, argument)?;
            if !self.at(Kind::RParen) {
                self.expect(Kind::Comma)?;
            }
        }
        self.next()?;
        Ok(arguments)
    }

    /// One argument, a spread or an expression; read as a cover when `cover`.
    pub(super) fn argument(&mut self, cover: bool) -> Result<Argument<'a>> {
        let start = self.start();
        let spread = self.eat(Kind::Ellipsis)?;
        if spread {
            self.enter(1)?;
        }
        let expression = match cover {
            true => self.assign_cover(false)?,
            false => self.assign(false)?,
        };
        if !spread {
            return Ok(Argument::Expression(expression));
        }
        self.leave(1);
        let span = self.span_from(start);
        Ok(Argument::SpreadElement(self.alloc(SpreadElement {
            span,
            argument: expression,
        })?))
    }

    fn new_expression(&mut self) -> Result<Expression<'a>> {
        let start = self.start();
        self.next()?;
        if self.at(Kind::Dot) {
            self.next()?;
            let token = self.token();
            if !(token.kind == Kind::Ident && token.name == "target") || token.escaped {
                return self.unexpected();
            }
            if !self.scope.new_target {
                return self.error_at(
                    Span::new(start, token.end),
                    "new.target only allowed within functions",
                );
            }
            self.next()?;
            let span = self.span_from(start);
            return Ok(Expression::NewTarget(self.alloc(NewTarget { span })?));
        }
        self.enter(1)?;
        let callee_start = self.start();
        let callee = match self.kind() {
            Kind::New => self.new_expression()?,
            Kind::Super => self.super_expression()?,
            Kind::Import if self.peek()?.kind == Kind::Dot => self.import_expression()?,
            Kind::Import => {
                return self.error_at(self.token().span(), "cannot use new with import");
            }
            _ => self.primary()?,
        };
        if is_bare_arrow(&callee) {
            return self.error_at(callee.span(), "invalid new expression");
        }
        let callee = self.chain(callee_start, callee, false)?;
        let arguments = match self.at(Kind::LParen) {
            true => self.arguments()?,
            false => self.vec(),
        };
        self.leave(1);
        let span = self.span_from(start);
        Ok(Expression::NewExpression(self.alloc(NewExpression {
            span,
            callee,
            arguments,
        })?))
    }

    /// `super(…)`, `super.x`, `super[x]`.
    fn super_expression(&mut self) -> Result<Expression<'a>> {
        let token = self.token();
        self.next()?;
        let span = token.span();
        let allowed = match self.kind() {
            Kind::LParen => self.scope.super_call,
            Kind::Dot | Kind::LBracket => self.scope.super_property,
            _ => return self.error_at(span, "'super' keyword unexpected here"),
        };
        if !allowed {
            return self.error_at(span, "'super' keyword unexpected here");
        }
        Ok(Expression::Super(self.alloc(Super { span })?))
    }

    /// `import(…)` and `import.meta`.
    fn import_expression(&mut self) -> Result<Expression<'a>> {
        let start = self.start();
        self.next()?;
        if self.eat(Kind::Dot)? {
            let token = self.token();
            if !(token.kind == Kind::Ident && token.name == "meta") || token.escaped {
                return self.unexpected();
            }
            if !self.module {
                return self.error_at(
                    Span::new(start, token.end),
                    "import.meta only allowed in modules",
                );
            }
            self.next()?;
            let span = self.span_from(start);
            return Ok(Expression::ImportMeta(self.alloc(ImportMeta { span })?));
        }
        if !self.at(Kind::LParen) {
            return self.unexpected();
        }
        self.next()?;
        self.enter(1)?;
        let source = self.assign(false)?;
        let mut options = None;
        if self.eat(Kind::Comma)? && !self.at(Kind::RParen) {
            options = Some(self.assign(false)?);
            self.eat(Kind::Comma)?;
        }
        self.expect(Kind::RParen)?;
        self.leave(1);
        let span = self.span_from(start);
        Ok(Expression::ImportExpression(self.alloc(
            ImportExpression {
                span,
                source,
                options,
            },
        )?))
    }

    fn primary(&mut self) -> Result<Expression<'a>> {
        match self.kind() {
            Kind::Ident => self.identifier_expression(),
            Kind::LParen => self.parenthesized(),
            Kind::LBracket => self.array_literal(),
            Kind::LBrace => self.object_literal(),
            Kind::Template => self.template_expression(),
            _ => self.literal_or_function(),
        }
    }

    #[inline(never)]
    fn template_expression(&mut self) -> Result<Expression<'a>> {
        let template = self.template(false)?;
        Ok(Expression::TemplateLiteral(self.alloc(template)?))
    }

    /// The primaries that do not nest an expression directly, out of the recursion's
    /// frames.
    #[inline(never)]
    fn literal_or_function(&mut self) -> Result<Expression<'a>> {
        let token = self.token();
        let span = token.span();
        match token.kind {
            Kind::This => {
                self.next()?;
                Ok(Expression::ThisExpression(
                    self.alloc(ThisExpression { span })?,
                ))
            }
            Kind::Number => {
                self.next()?;
                let raw =
                    std::str::from_utf8(&self.lex.text()[span.start as usize..span.end as usize])
                        .unwrap_or_default();
                Ok(Expression::NumericLiteral(self.alloc(NumericLiteral {
                    span,
                    value: token.number,
                    raw,
                    base: token.base,
                })?))
            }
            Kind::BigInt => {
                self.next()?;
                let raw =
                    std::str::from_utf8(&self.lex.text()[span.start as usize..span.end as usize])
                        .unwrap_or_default();
                Ok(Expression::BigIntLiteral(self.alloc(BigIntLiteral {
                    span,
                    raw,
                    base: token.base,
                })?))
            }
            Kind::String => {
                let literal = self.string_literal()?;
                Ok(Expression::StringLiteral(self.alloc(literal)?))
            }
            Kind::True | Kind::False => {
                self.next()?;
                let value = token.kind == Kind::True;
                Ok(Expression::BooleanLiteral(
                    self.alloc(BooleanLiteral { span, value })?,
                ))
            }
            Kind::Null => {
                self.next()?;
                Ok(Expression::NullLiteral(self.alloc(NullLiteral { span })?))
            }
            Kind::Function => {
                let function =
                    self.function(token.start, FunctionType::FunctionExpression, false)?;
                Ok(Expression::FunctionExpression(function))
            }
            Kind::Class => {
                let class = self.class(ClassType::ClassExpression)?;
                Ok(Expression::ClassExpression(class))
            }
            Kind::Slash | Kind::SlashEq => {
                self.lex.reread_regexp(self.budget)?;
                let token = self.token();
                let text = &self.lex.text()[token.start as usize..token.end as usize];
                let close = text.iter().rposition(|byte| *byte == b'/').unwrap_or(0);
                let pattern = &text[1..close];
                let flags = std::str::from_utf8(&text[close + 1..]).unwrap_or_default();
                // The engine's compile of the pattern recurses as deep as it nests.
                let room = MAX_DEPTH - self.depth;
                match pattern_depth(pattern, flags.contains('v'), room) {
                    Ok(units) => {
                        self.enter(units)?;
                        self.leave(units);
                    }
                    Err(at) => {
                        let at = token.start + 1 + at as u32;
                        return error("the source is nested too deeply", at, at + 1);
                    }
                }
                self.next()?;
                Ok(Expression::RegExpLiteral(self.alloc(RegExpLiteral {
                    span: token.span(),
                    pattern,
                    flags,
                })?))
            }
            _ => self.unexpected(),
        }
    }

    pub(super) fn string_literal(&mut self) -> Result<StringLiteral<'a>> {
        let token = self.token();
        if token.kind != Kind::String {
            return self.unexpected();
        }
        let raw = &self.lex.text()[token.start as usize + 1..token.end as usize - 1];
        self.next()?;
        Ok(StringLiteral {
            span: token.span(),
            raw,
        })
    }

    /// An identifier in an expression: `async` functions and arrows, a one-parameter
    /// arrow, or a reference.
    #[inline(never)]
    fn identifier_expression(&mut self) -> Result<Expression<'a>> {
        let token = self.token();
        let arrow_here = token.start == self.assign_start;
        if token.name == "async" && !token.escaped {
            let next = self.peek()?;
            if !next.newline_before {
                match next.kind {
                    Kind::Function => {
                        self.next()?;
                        let function =
                            self.function(token.start, FunctionType::FunctionExpression, true)?;
                        return Ok(Expression::FunctionExpression(function));
                    }
                    Kind::Ident if arrow_here => {
                        let mark = self.lex.mark();
                        self.next()?;
                        let after = self.peek()?;
                        if after.kind == Kind::Arrow && !after.newline_before {
                            return self.identifier_arrow(token.start, true);
                        }
                        self.lex.reset(mark);
                    }
                    Kind::LParen if arrow_here => return self.async_call_or_arrow(),
                    _ => {}
                }
            }
        }
        if arrow_here {
            let next = self.peek()?;
            if next.kind == Kind::Arrow && !next.newline_before {
                return self.identifier_arrow(token.start, false);
            }
        }
        let identifier = self.identifier_reference()?;
        Ok(Expression::Identifier(self.alloc(identifier)?))
    }

    /// An IdentifierReference, checked against the words reserved here.
    pub(super) fn identifier_reference(&mut self) -> Result<IdentifierReference<'a>> {
        let token = self.token();
        if token.kind != Kind::Ident {
            return self.unexpected();
        }
        self.check_identifier(&token, false)?;
        if token.name == "arguments" && self.scope.no_arguments {
            return self.error_at(token.span(), "'arguments' is not allowed in class field initializer or static initialization block");
        }
        self.next()?;
        self.reference(token.name, token.span(), ReferenceFlags::Read)
    }

    /// Fails when `token` may not name a binding or be a reference here: a reserved word,
    /// one strict code reserves, or `yield` and `await` where they are operators.
    pub(super) fn check_identifier(&mut self, token: &Token<'a>, binding: bool) -> Result<()> {
        let name = token.name;
        let span = token.span();
        if super::super::lexer::keyword(name).is_some() {
            return self.error_at(span, "keyword must not contain escaped characters");
        }
        if self.strict() && is_strict_reserved(name) {
            return self.error_at(span, format!("'{name}' is a reserved word in strict mode"));
        }
        match name {
            "yield" if self.scope.r#yield => self.error_at(span, "yield is a reserved identifier"),
            "await" if self.scope.r#await || self.scope.await_reserved || self.module => {
                self.error_at(span, "await is a reserved identifier")
            }
            "eval" | "arguments" if binding && self.strict() => self.error_at(
                span,
                format!("invalid binding name '{name}' in strict mode"),
            ),
            "await" => {
                self.await_identifier = self.await_identifier.or(Some(span));
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// `( … )`: a parenthesized expression, or the parameters of an arrow when `=>` follows.
    #[inline(never)]
    fn parenthesized(&mut self) -> Result<Expression<'a>> {
        let start = self.start();
        let arrow_here = start == self.assign_start;
        let outer_yield = self.yield_or_await.take();
        let outer_await = self.await_identifier.take();
        let scopes = self.scopes.analysis.scopes_len();
        let references = self.scopes.analysis.references_len();
        self.next()?;
        self.enter(1)?;
        let mut items = self.vec();
        let mut rest: Option<(Expression<'a>, Span)> = None;
        let mut trailing_comma = None;
        while !self.at(Kind::RParen) {
            if self.at(Kind::Ellipsis) && arrow_here {
                let rest_start = self.start();
                self.next()?;
                let target = self.assign_cover(false)?;
                rest = Some((target, self.span_from(rest_start)));
                break;
            }
            let item = self.assign_cover(false)?;
            self.push(&mut items, item)?;
            if self.at(Kind::Comma) {
                let comma = self.token().span();
                self.next()?;
                if self.at(Kind::RParen) {
                    trailing_comma = Some(comma);
                }
            } else {
                break;
            }
        }
        self.expect(Kind::RParen)?;
        self.leave(1);
        let next = self.token();
        if arrow_here && next.kind == Kind::Arrow && !next.newline_before {
            let inner_yield = self.yield_or_await.take();
            self.yield_or_await = outer_yield;
            let inner_await = self.await_identifier.take();
            self.await_identifier = outer_await;
            if let Some(span) = inner_yield {
                return self.error_at(span, "yield and await are not allowed in the parameters");
            }
            // An `await` in a nested arrow's parameters is in the cover around it too.
            self.await_identifier = self.await_identifier.or(inner_await);
            self.cover = Cover::default();
            let cover = ArrowCover {
                start,
                items,
                rest,
                scopes,
                references,
                is_async: false,
            };
            return self.arrow_from_cover(cover);
        }
        self.yield_or_await = outer_yield.or(self.yield_or_await);
        self.await_identifier = outer_await.or(self.await_identifier);
        if let Some((_, span)) = rest {
            return self.error_at(span, "unexpected token: '...'");
        }
        if let Some(span) = trailing_comma {
            return self.error_at(span, "unexpected token: ','");
        }
        if items.is_empty() {
            return self.error_at(self.span_from(start), "unexpected token: ')'");
        }
        let expression = match items.len() {
            1 => items.pop().expect("one item"),
            _ => {
                let first = items[0].span().start;
                let last = items[items.len() - 1].span().end;
                let span = Span::new(first, last);
                Expression::SequenceExpression(self.alloc(SequenceExpression {
                    span,
                    expressions: items,
                })?)
            }
        };
        let span = self.span_from(start);
        Ok(Expression::ParenthesizedExpression(
            self.alloc(ParenthesizedExpression { span, expression })?,
        ))
    }

    /// `async ( … )`: the parameters of an async arrow when `=>` follows, else a call.
    fn async_call_or_arrow(&mut self) -> Result<Expression<'a>> {
        let token = self.token();
        let start = token.start;
        let outer_yield = self.yield_or_await.take();
        let outer_await = self.await_identifier.take();
        let outer_cover = std::mem::take(&mut self.cover);
        let scopes = self.scopes.analysis.scopes_len();
        let references = self.scopes.analysis.references_len();
        let callee = self.reference(token.name, token.span(), ReferenceFlags::Read)?;
        let callee = Expression::Identifier(self.alloc(callee)?);
        self.next()?;
        self.next()?;
        self.enter(ASYNC_CALL_UNITS)?;
        let mut items = self.vec();
        let mut rest = None;
        while !self.at(Kind::RParen) {
            let argument = self.argument(true)?;
            if let (Argument::SpreadElement(_), true) = (&argument, rest.is_none()) {
                rest = Some(argument.span());
            } else if rest.is_some() {
                // A spread before another argument is no rest parameter.
                rest = Some(Span::new(u32::MAX, u32::MAX));
            }
            self.push(&mut items, argument)?;
            if !self.at(Kind::RParen) {
                self.expect(Kind::Comma)?;
                if self.at(Kind::RParen) && rest.is_some() {
                    rest = Some(Span::new(u32::MAX, u32::MAX));
                }
            }
        }
        self.next()?;
        self.leave(ASYNC_CALL_UNITS);
        let next = self.token();
        let inner_yield = self.yield_or_await.take();
        let inner_await = self.await_identifier.take();
        self.yield_or_await = outer_yield;
        self.await_identifier = outer_await;
        if next.kind == Kind::Arrow && !next.newline_before {
            if let Some(span) = inner_yield.or(inner_await) {
                return self.error_at(span, "yield and await are not allowed in the parameters");
            }
            if let Some(span) = rest
                && span.start == u32::MAX
            {
                return self.error_at(self.span_from(start), "invalid rest parameter");
            }
            self.cover = outer_cover;
            if let Expression::Identifier(identifier) = &callee
                && let Some(id) = identifier.reference_id.get()
            {
                self.scopes.remove_reference(id);
            }
            let mut expressions = self.vec();
            let mut rest_target = None;
            for argument in items {
                match argument {
                    Argument::Expression(expression) => self.push(&mut expressions, expression)?,
                    Argument::SpreadElement(spread) => {
                        let spread = bumpalo::boxed::Box::into_inner(spread);
                        rest_target = Some((spread.argument, spread.span));
                    }
                }
            }
            let cover = ArrowCover {
                start,
                items: expressions,
                rest: rest_target,
                scopes,
                references,
                is_async: true,
            };
            return self.arrow_from_cover(cover);
        }
        self.yield_or_await = self.yield_or_await.or(inner_yield);
        self.await_identifier = self.await_identifier.or(inner_await);
        if let Some((span, message)) = self.cover.first() {
            return self.error_at(span, message);
        }
        self.cover = outer_cover;
        let span = self.span_from(start);
        Ok(Expression::CallExpression(self.alloc(CallExpression {
            span,
            callee,
            arguments: items,
            optional: false,
        })?))
    }

    /// `x => …`, at `x`.
    fn identifier_arrow(&mut self, start: u32, is_async: bool) -> Result<Expression<'a>> {
        let scopes = self.scopes.analysis.scopes_len();
        let references = self.scopes.analysis.references_len();
        let token = self.token();
        let identifier = self.reference(token.name, token.span(), ReferenceFlags::Read)?;
        self.next()?;
        let mut items = self.vec();
        let item = Expression::Identifier(self.alloc(identifier)?);
        self.push(&mut items, item)?;
        let cover = ArrowCover {
            start,
            items,
            rest: None,
            scopes,
            references,
            is_async,
        };
        self.arrow_from_cover(cover)
    }

    /// `[ … ]`, which may become an array pattern.
    #[inline(never)]
    fn array_literal(&mut self) -> Result<Expression<'a>> {
        let start = self.start();
        self.next()?;
        self.enter(1)?;
        let mut elements = self.vec();
        while !self.at(Kind::RBracket) {
            if self.at(Kind::Comma) {
                let span = self.token().span();
                self.next()?;
                self.push(
                    &mut elements,
                    ArrayExpressionElement::Elision(Elision { span }),
                )?;
                continue;
            }
            let element_start = self.start();
            let element = match self.eat(Kind::Ellipsis)? {
                true => {
                    self.enter(1)?;
                    let argument = self.assign_cover(false)?;
                    self.leave(1);
                    if self.at(Kind::Comma) {
                        Self::remember(self.budget, &mut self.rest_with_comma, start, ())?;
                    }
                    let span = self.span_from(element_start);
                    ArrayExpressionElement::SpreadElement(
                        self.alloc(SpreadElement { span, argument })?,
                    )
                }
                false => ArrayExpressionElement::Expression(self.assign_cover(false)?),
            };
            self.push(&mut elements, element)?;
            if !self.at(Kind::RBracket) {
                self.expect(Kind::Comma)?;
            }
        }
        self.next()?;
        self.leave(1);
        let span = self.span_from(start);
        Ok(Expression::ArrayExpression(
            self.alloc(ArrayExpression { span, elements })?,
        ))
    }

    /// `{ … }`, which may become an object pattern.
    #[inline(never)]
    fn object_literal(&mut self) -> Result<Expression<'a>> {
        let start = self.start();
        self.next()?;
        self.enter(1)?;
        let mut properties = self.vec();
        let mut has_proto = false;
        while !self.at(Kind::RBrace) {
            let property = self.object_property(start, &mut has_proto)?;
            self.push(&mut properties, property)?;
            if !self.at(Kind::RBrace) {
                self.expect(Kind::Comma)?;
            }
        }
        self.next()?;
        self.leave(1);
        let span = self.span_from(start);
        Ok(Expression::ObjectExpression(
            self.alloc(ObjectExpression { span, properties })?,
        ))
    }

    fn object_property(
        &mut self,
        literal: u32,
        has_proto: &mut bool,
    ) -> Result<ObjectPropertyKind<'a>> {
        let start = self.start();
        if self.eat(Kind::Ellipsis)? {
            self.enter(1)?;
            let argument = self.assign_cover(false)?;
            self.leave(1);
            if self.at(Kind::Comma) {
                Self::remember(self.budget, &mut self.rest_with_comma, literal, ())?;
            }
            let span = self.span_from(start);
            return Ok(ObjectPropertyKind::SpreadProperty(
                self.alloc(SpreadElement { span, argument })?,
            ));
        }
        let (kind, is_async, generator) = self.method_prefix()?;
        let key_token = self.token();
        let (key, computed) = self.property_key()?;
        if let PropertyKey::PrivateIdentifier(_) = key {
            return self.error_at(key.span(), "unexpected private name");
        }
        let is_method =
            kind != PropertyKind::Init || is_async || generator || self.at(Kind::LParen);
        if is_method {
            let method = match kind {
                PropertyKind::Get => function::MethodKind::Get,
                PropertyKind::Set => function::MethodKind::Set,
                PropertyKind::Init => function::MethodKind::Method,
            };
            let value = self.method(start, method, is_async, generator, false)?;
            let span = self.span_from(start);
            let property = ObjectProperty {
                span,
                kind,
                key,
                value: Expression::FunctionExpression(value),
                method: kind == PropertyKind::Init,
                shorthand: false,
                computed,
            };
            return Ok(ObjectPropertyKind::ObjectProperty(self.alloc(property)?));
        }
        if self.eat(Kind::Colon)? {
            let is_proto = !computed
                && (matches!(&key, PropertyKey::StaticIdentifier(name) if name.name == "__proto__")
                    || matches!(&key, PropertyKey::Expression(Expression::StringLiteral(text)) if text.raw == b"__proto__"));
            if is_proto {
                if *has_proto {
                    self.cover.duplicate_proto = self.cover.duplicate_proto.or(Some(key.span()));
                }
                *has_proto = true;
            }
            let value = self.assign_cover(false)?;
            let span = self.span_from(start);
            let property = ObjectProperty {
                span,
                kind,
                key,
                value,
                method: false,
                shorthand: false,
                computed,
            };
            return Ok(ObjectPropertyKind::ObjectProperty(self.alloc(property)?));
        }
        // A shorthand property, `{ a }` or `{ a = 1 }` (only a pattern).
        if key_token.kind != Kind::Ident || computed {
            return self.unexpected();
        }
        self.check_identifier(&key_token, false)?;
        if key_token.name == "arguments" && self.scope.no_arguments {
            return self.error_at(key_token.span(), "'arguments' is not allowed in class field initializer or static initialization block");
        }
        let reference = self.reference(key_token.name, key_token.span(), ReferenceFlags::Read)?;
        let mut value = Expression::Identifier(self.alloc(reference)?);
        if self.at(Kind::Eq) {
            let eq = self.token().span();
            self.cover.initializer = self.cover.initializer.or(Some(eq));
            self.next()?;
            self.enter(1)?;
            let init = self.assign(false)?;
            self.leave(1);
            let target = self.simple_target(value, AssignmentOperator::Assign)?;
            let span = self.span_from(start);
            value = Expression::AssignmentExpression(self.alloc(AssignmentExpression {
                span,
                operator: AssignmentOperator::Assign,
                left: target,
                right: init,
            })?);
        }
        let span = self.span_from(start);
        let property = ObjectProperty {
            span,
            kind,
            key,
            value,
            method: false,
            shorthand: true,
            computed: false,
        };
        Ok(ObjectPropertyKind::ObjectProperty(self.alloc(property)?))
    }

    /// The prefixes of a method: `get`, `set`, `async`, `*`, each when a key follows.
    pub(super) fn method_prefix(&mut self) -> Result<(PropertyKind, bool, bool)> {
        let mut kind = PropertyKind::Init;
        let mut is_async = false;
        let token = self.token();
        if token.kind == Kind::Ident
            && !token.escaped
            && matches!(token.name, "get" | "set" | "async")
        {
            let next = self.peek()?;
            let key_follows = matches!(
                next.kind,
                Kind::Ident
                    | Kind::String
                    | Kind::Number
                    | Kind::BigInt
                    | Kind::LBracket
                    | Kind::PrivateName
            ) || next.kind.is_keyword()
                || (next.kind == Kind::Star && token.name == "async");
            let allowed = match token.name {
                "async" => key_follows && !next.newline_before,
                _ => key_follows && next.kind != Kind::Star,
            };
            if allowed {
                self.next()?;
                match token.name {
                    "get" => kind = PropertyKind::Get,
                    "set" => kind = PropertyKind::Set,
                    _ => is_async = true,
                }
            }
        }
        let generator = kind == PropertyKind::Init && self.eat(Kind::Star)?;
        Ok((kind, is_async, generator))
    }

    /// A property's key: a name, a string, a number, `[expression]` or a private name;
    /// whether it is computed.
    pub(super) fn property_key(&mut self) -> Result<(PropertyKey<'a>, bool)> {
        let token = self.token();
        let key = match token.kind {
            Kind::String => {
                let literal = self.string_literal()?;
                PropertyKey::Expression(Expression::StringLiteral(self.alloc(literal)?))
            }
            Kind::Number | Kind::BigInt => PropertyKey::Expression(self.primary()?),
            Kind::LBracket => {
                self.next()?;
                self.enter(1)?;
                let expression = self.assign(false)?;
                self.leave(1);
                self.expect(Kind::RBracket)?;
                return Ok((PropertyKey::Expression(expression), true));
            }
            Kind::PrivateName => {
                self.next()?;
                let name = PrivateIdentifier {
                    span: token.span(),
                    name: token.name,
                };
                PropertyKey::PrivateIdentifier(self.alloc(name)?)
            }
            _ => {
                let name = self.identifier_name()?;
                PropertyKey::StaticIdentifier(self.alloc(name)?)
            }
        };
        Ok((key, false))
    }

    /// A template, at its first part; `tagged` lets an invalid escape through.
    pub(super) fn template(&mut self, tagged: bool) -> Result<TemplateLiteral<'a>> {
        let start = self.start();
        let mut quasis = self.vec();
        let mut expressions = self.vec();
        let mut entered = false;
        loop {
            let token = self.token();
            if token.kind != Kind::Template {
                return self.unexpected();
            }
            let close = if token.tail { 1 } else { 2 };
            let raw = &self.lex.text()[token.start as usize + 1..token.end as usize - close];
            if !tagged && !token.cooks {
                return self.error_at(token.span(), "malformed escape sequence in template");
            }
            let element = TemplateElement {
                span: Span::new(token.start + 1, token.end - close as u32),
                raw,
                tail: token.tail,
                cooks: token.cooks,
            };
            self.push(&mut quasis, element)?;
            if token.tail {
                self.next()?;
                break;
            }
            if !entered {
                self.enter(1)?;
                entered = true;
            }
            self.next()?;
            let expression = self.expression(false)?;
            self.push(&mut expressions, expression)?;
            if !self.at(Kind::RBrace) {
                return self.unexpected();
            }
            self.lex.reread_template(self.budget)?;
        }
        if entered {
            self.leave(1);
        }
        let span = self.span_from(start);
        Ok(TemplateLiteral {
            span,
            quasis,
            expressions,
        })
    }
}

/// Whether `expression` is an arrow without parentheses, which nothing may follow but what
/// follows an assignment expression.
pub(super) fn is_bare_arrow(expression: &Expression) -> bool {
    matches!(expression, Expression::ArrowFunctionExpression(_))
}

/// Whether `expression` reads a private name: `x.#y`, or an optional chain ending in one.
fn is_private_member(expression: &Expression) -> bool {
    match expression {
        Expression::PrivateFieldExpression(_) => true,
        Expression::ChainExpression(chain) => {
            matches!(chain.expression, ChainElement::PrivateFieldExpression(_))
        }
        _ => false,
    }
}

/// What a cover read that becomes an arrow's parameters.
pub(super) struct ArrowCover<'a> {
    pub start: u32,
    pub items: Vec<'a, Expression<'a>>,
    pub rest: Option<(Expression<'a>, Span)>,
    /// The counts of scopes and references before the cover: what was made since moves
    /// into the arrow's scope.
    pub scopes: usize,
    pub references: usize,
    pub is_async: bool,
}

/// The units of a class of a pattern, as the engine's compile of patterns counts them.
const CLASS_UNITS: u32 = 2;

/// How deep a regular expression's pattern nests where its compile recurses, in units: its
/// own disjunction and each group in a group one, each class, and with `v` each class in a
/// class, two. Past `room`, where the bracket that went too deep is.
fn pattern_depth(pattern: &[u8], sets: bool, room: u32) -> std::result::Result<u32, usize> {
    let (mut depth, mut deepest, mut classes) = (1u32, 1u32, 0u32);
    let mut bytes = pattern.iter().enumerate();
    while let Some((at, &byte)) = bytes.next() {
        match byte {
            b'\\' => {
                bytes.next();
            }
            b'[' if classes == 0 || sets => {
                classes += 1;
                depth += CLASS_UNITS;
            }
            b']' if classes > 0 => {
                classes -= 1;
                depth -= CLASS_UNITS;
            }
            b'(' if classes == 0 => depth += 1,
            b')' if classes == 0 => depth = depth.saturating_sub(1).max(1),
            _ => {}
        }
        if depth > room {
            return Err(at);
        }
        deepest = deepest.max(depth);
    }
    Ok(deepest)
}
