//! Statements and declarations.

use super::*;

impl<'a, 'b> Parser<'a, 'b> {
    /// A StatementListItem: a statement or a declaration.
    pub(super) fn statement_list_item(&mut self) -> Result<Statement<'a>> {
        let token = self.token();
        match token.kind {
            Kind::Function => {
                let function =
                    self.function(token.start, FunctionType::FunctionDeclaration, false)?;
                Ok(Statement::FunctionDeclaration(function))
            }
            Kind::Class => {
                let class = self.class(ClassType::ClassDeclaration)?;
                Ok(Statement::ClassDeclaration(class))
            }
            Kind::Const => self.lexical_declaration(VariableDeclarationKind::Const),
            Kind::Ident if self.at_let_declaration()? => {
                self.lexical_declaration(VariableDeclarationKind::Let)
            }
            Kind::Ident if self.at_async_function()? => {
                self.next()?;
                let function =
                    self.function(token.start, FunctionType::FunctionDeclaration, true)?;
                Ok(Statement::FunctionDeclaration(function))
            }
            Kind::Import | Kind::Export if !self.module => {
                if token.kind == Kind::Import {
                    let next = self.peek()?;
                    if matches!(next.kind, Kind::LParen | Kind::Dot) {
                        return self.statement();
                    }
                }
                self.error_at(
                    token.span(),
                    format!(
                        "{} is only allowed at the top level of a module",
                        if token.kind == Kind::Import {
                            "import"
                        } else {
                            "export"
                        }
                    ),
                )
            }
            _ => self.statement(),
        }
    }

    /// Whether the token is `let` starting a declaration: followed by a name, `[` or `{`.
    fn at_let_declaration(&mut self) -> Result<bool> {
        if !self.at_word("let") {
            return Ok(false);
        }
        let next = self.peek()?;
        Ok(matches!(
            next.kind,
            Kind::LBracket | Kind::LBrace | Kind::Ident
        ))
    }

    /// Whether the token is `async` before `function` on the same line.
    fn at_async_function(&mut self) -> Result<bool> {
        if !self.at_word("async") {
            return Ok(false);
        }
        let next = self.peek()?;
        Ok(next.kind == Kind::Function && !next.newline_before)
    }

    /// `let` or `const` declarations, ended by a semicolon.
    fn lexical_declaration(&mut self, kind: VariableDeclarationKind) -> Result<Statement<'a>> {
        let declaration = self.variable_declaration(kind, false, true)?;
        self.semicolon()?;
        let declaration = self.finish_declaration(declaration)?;
        Ok(Statement::VariableDeclaration(declaration))
    }

    /// Sets a declaration's span to end where the parser is.
    fn finish_declaration(
        &mut self,
        mut declaration: VariableDeclaration<'a>,
    ) -> Result<Box<'a, VariableDeclaration<'a>>> {
        declaration.span.end = self.prev_end();
        self.alloc(declaration)
    }

    /// The declarators after `var`, `let` or `const` (the keyword is the token). In a `for`
    /// head (`no_in`), initialisers are not required, and the caller checks them.
    pub(super) fn variable_declaration(
        &mut self,
        kind: VariableDeclarationKind,
        no_in: bool,
        initializers: bool,
    ) -> Result<VariableDeclaration<'a>> {
        let start = self.start();
        self.next()?;
        let what = match kind {
            VariableDeclarationKind::Var => Declare::Var,
            VariableDeclarationKind::Let => Declare::Let,
            VariableDeclarationKind::Const => Declare::Const,
        };
        let mut declarations = self.vec();
        loop {
            let declarator_start = self.start();
            let id = self.binding_pattern(what)?;
            let init = match self.eat(Kind::Eq)? {
                true => {
                    self.enter(1)?;
                    let init = self.assign(no_in)?;
                    self.leave(1);
                    Some(init)
                }
                false => None,
            };
            if initializers && init.is_none() {
                let needs = kind == VariableDeclarationKind::Const
                    || !matches!(id, BindingPattern::BindingIdentifier(_));
                if needs {
                    return self.error_at(id.span(), "missing initializer in declaration");
                }
            }
            let span = self.span_from(declarator_start);
            self.push(
                &mut declarations,
                VariableDeclarator {
                    span,
                    kind,
                    id,
                    init,
                },
            )?;
            if !self.eat(Kind::Comma)? {
                break;
            }
        }
        Ok(VariableDeclaration {
            span: self.span_from(start),
            kind,
            declarations,
        })
    }

    /// A Statement: no declaration but what Annex B allows.
    pub(super) fn statement(&mut self) -> Result<Statement<'a>> {
        let in_clause = std::mem::take(&mut self.in_clause);
        let label_chain = self.label_chain.take();
        let token = self.token();
        let start = token.start;
        match token.kind {
            Kind::LBrace => Ok(Statement::BlockStatement(self.block_statement()?)),
            Kind::Semi => {
                self.next()?;
                Ok(Statement::EmptyStatement(
                    self.alloc(EmptyStatement { span: token.span() })?,
                ))
            }
            Kind::Var => {
                let declaration =
                    self.variable_declaration(VariableDeclarationKind::Var, false, true)?;
                self.semicolon()?;
                Ok(Statement::VariableDeclaration(
                    self.finish_declaration(declaration)?,
                ))
            }
            Kind::If => self.if_statement(),
            Kind::For => self.for_statement(),
            Kind::While => {
                self.next()?;
                let test = self.parenthesized_test()?;
                let body = self.loop_body()?;
                let span = self.span_from(start);
                Ok(Statement::WhileStatement(self.alloc(WhileStatement {
                    span,
                    test,
                    body,
                })?))
            }
            Kind::Do => {
                self.next()?;
                let body = self.loop_body()?;
                self.expect(Kind::While)?;
                let test = self.parenthesized_test()?;
                // A semicolon is inserted after `do … while (…)` whatever follows.
                self.eat(Kind::Semi)?;
                let span = self.span_from(start);
                Ok(Statement::DoWhileStatement(
                    self.alloc(DoWhileStatement { span, body, test })?,
                ))
            }
            Kind::Continue | Kind::Break => self.jump(token.kind == Kind::Break),
            Kind::Return => {
                if !self.scope.r#return {
                    return self.error_at(token.span(), "return not in a function");
                }
                self.next()?;
                let argument = match self.can_insert_semicolon() {
                    true => None,
                    false => Some(self.expression(false)?),
                };
                self.semicolon()?;
                let span = self.span_from(start);
                Ok(Statement::ReturnStatement(
                    self.alloc(ReturnStatement { span, argument })?,
                ))
            }
            Kind::Throw => {
                self.next()?;
                if self.token().newline_before {
                    return self.error_at(self.token().span(), "line break after throw");
                }
                let argument = self.expression(false)?;
                self.semicolon()?;
                let span = self.span_from(start);
                Ok(Statement::ThrowStatement(
                    self.alloc(ThrowStatement { span, argument })?,
                ))
            }
            Kind::With => {
                if self.strict() {
                    return self.error_at(token.span(), "invalid keyword: with");
                }
                self.next()?;
                let object = self.parenthesized_test()?;
                let scope_id = self.enter_scope(ScopeFlags::With, start)?;
                let body = self.nested_statement();
                self.exit_scope();
                let body = body?;
                let span = self.span_from(start);
                Ok(Statement::WithStatement(self.alloc(WithStatement {
                    span,
                    object,
                    body,
                    scope_id: std::cell::Cell::new(Some(scope_id)),
                })?))
            }
            Kind::Switch => self.switch_statement(),
            Kind::Try => self.try_statement(),
            Kind::Debugger => {
                self.next()?;
                self.semicolon()?;
                let span = self.span_from(start);
                Ok(Statement::DebuggerStatement(
                    self.alloc(DebuggerStatement { span })?,
                ))
            }
            Kind::Function => {
                self.error_at(token.span(), "function declarations are not allowed here")
            }
            Kind::Class | Kind::Const => {
                self.error_at(token.span(), "lexical declarations are not allowed here")
            }
            Kind::Ident => {
                if self.at_word("let") {
                    let next = self.peek()?;
                    if next.kind == Kind::LBracket {
                        return self
                            .error_at(token.span(), "lexical declarations are not allowed here");
                    }
                }
                if self.at_async_function()? {
                    return self.error_at(
                        token.span(),
                        "async function declarations are not allowed here",
                    );
                }
                let next = self.peek()?;
                if next.kind == Kind::Colon
                    && !(token.name == "yield" && self.scope.r#yield)
                    && !(token.name == "await" && (self.scope.r#await || self.scope.await_reserved))
                {
                    return self.labeled_statement(in_clause, label_chain);
                }
                self.expression_statement()
            }
            Kind::Import if self.module => {
                let next = self.peek()?;
                if matches!(next.kind, Kind::LParen | Kind::Dot) {
                    return self.expression_statement();
                }
                self.error_at(
                    token.span(),
                    "import is only allowed at the top level of a module",
                )
            }
            Kind::Export if self.module => self.error_at(
                token.span(),
                "export is only allowed at the top level of a module",
            ),
            _ => self.expression_statement(),
        }
    }

    fn expression_statement(&mut self) -> Result<Statement<'a>> {
        let start = self.start();
        let expression = self.expression(false)?;
        self.semicolon()?;
        let span = self.span_from(start);
        Ok(Statement::ExpressionStatement(
            self.alloc(ExpressionStatement { span, expression })?,
        ))
    }

    /// `( expression )` after `if`, `while`, `with`, `switch`.
    fn parenthesized_test(&mut self) -> Result<Expression<'a>> {
        self.expect(Kind::LParen)?;
        let test = self.expression(false)?;
        self.expect(Kind::RParen)?;
        Ok(test)
    }

    /// `{ statements }` in a scope of its own.
    pub(super) fn block_statement(&mut self) -> Result<Box<'a, BlockStatement<'a>>> {
        let start = self.start();
        self.expect(Kind::LBrace)?;
        let scope_id = self.enter_scope(ScopeFlags::empty(), start)?;
        self.enter(1)?;
        let mut body = self.vec();
        let result: Result<()> = (|| {
            while !self.at(Kind::RBrace) {
                let statement = self.statement_list_item()?;
                self.push(&mut body, statement)?;
            }
            self.next()
        })();
        self.leave(1);
        self.exit_scope();
        result?;
        let span = self.span_from(start);
        self.alloc(BlockStatement {
            span,
            body,
            scope_id: std::cell::Cell::new(Some(scope_id)),
        })
    }

    /// A statement nested in another, one level deeper; the body of an `if`, a loop or a
    /// `with`, where no labelled function may stand.
    fn nested_statement(&mut self) -> Result<Statement<'a>> {
        self.enter(1)?;
        self.in_clause = true;
        let statement = self.statement();
        self.in_clause = false;
        self.leave(1);
        statement
    }

    /// The body of an `if`: in sloppy code a function declaration may stand there, as if
    /// in a block (Annex B).
    fn if_clause(&mut self) -> Result<Statement<'a>> {
        if self.at(Kind::Function) && !self.strict() {
            let start = self.start();
            let next = self.peek()?;
            if next.kind == Kind::Star {
                return self.error_at(next.span(), "generator declarations are not allowed here");
            }
            self.enter(1)?;
            let scope_id = self.enter_scope(ScopeFlags::empty(), start)?;
            let function = self.function(start, FunctionType::FunctionDeclaration, false);
            self.exit_scope();
            self.leave(1);
            let function = function?;
            let span = function.span;
            let mut body = self.vec();
            self.push(&mut body, Statement::FunctionDeclaration(function))?;
            return Ok(Statement::BlockStatement(self.alloc(BlockStatement {
                span,
                body,
                scope_id: std::cell::Cell::new(Some(scope_id)),
            })?));
        }
        self.nested_statement()
    }

    fn if_statement(&mut self) -> Result<Statement<'a>> {
        let start = self.start();
        self.next()?;
        let test = self.parenthesized_test()?;
        let consequent = self.if_clause()?;
        let alternate = match self.eat(Kind::Else)? {
            true => Some(self.if_clause()?),
            false => None,
        };
        let span = self.span_from(start);
        Ok(Statement::IfStatement(self.alloc(IfStatement {
            span,
            test,
            consequent,
            alternate,
        })?))
    }

    /// A loop's body, where `break` and `continue` may stand.
    fn loop_body(&mut self) -> Result<Statement<'a>> {
        let jumps = self.jumps;
        self.jumps.in_loop = true;
        self.jumps.in_breakable = true;
        let body = self.nested_statement();
        self.jumps = jumps;
        body
    }

    fn jump(&mut self, is_break: bool) -> Result<Statement<'a>> {
        let start = self.start();
        let keyword = self.token().span();
        self.next()?;
        let mut label = None;
        let token = self.token();
        if token.kind == Kind::Ident && !token.newline_before {
            let found = self.labels[self.jumps.labels_from..]
                .iter()
                .rev()
                .find(|label| label.name == token.name)
                .copied();
            match found {
                None => {
                    let message = format!("undefined label '{}'", shorten(token.name));
                    return self.error_at(token.span(), message);
                }
                Some(found) if !is_break && !found.is_loop => {
                    let message = format!("continue must target a loop: '{}'", shorten(token.name));
                    return self.error_at(token.span(), message);
                }
                Some(_) => {}
            }
            self.next()?;
            label = Some(LabelIdentifier {
                span: token.span(),
                name: token.name,
            });
        } else if is_break && !self.jumps.in_breakable {
            return self.error_at(keyword, "break must be inside loop or switch");
        } else if !is_break && !self.jumps.in_loop {
            return self.error_at(keyword, "continue must be inside loop");
        }
        self.semicolon()?;
        let span = self.span_from(start);
        Ok(match is_break {
            true => Statement::BreakStatement(self.alloc(BreakStatement { span, label })?),
            false => Statement::ContinueStatement(self.alloc(ContinueStatement { span, label })?),
        })
    }

    /// A labelled statement; `chain` is where the labels it is the body of start.
    fn labeled_statement(
        &mut self,
        in_clause: bool,
        chain: Option<usize>,
    ) -> Result<Statement<'a>> {
        let start = self.start();
        let token = self.token();
        self.check_identifier(&token, false)?;
        if self.labels[self.jumps.labels_from..]
            .iter()
            .any(|label| label.name == token.name)
        {
            let message = format!("duplicate label '{}'", shorten(token.name));
            return self.error_at(token.span(), message);
        }
        self.next()?;
        self.expect(Kind::Colon)?;
        let chain = chain.unwrap_or(self.labels.len());
        let label = Label {
            name: token.name,
            is_loop: false,
        };
        self.arena.push(self.budget, &mut self.labels, label)?;
        // A label labels a loop when a loop follows, through other labels.
        if matches!(self.kind(), Kind::For | Kind::While | Kind::Do) {
            for label in &mut self.labels[chain..] {
                label.is_loop = true;
            }
        }
        let jumps = self.jumps;
        let body = if self.at(Kind::Function) {
            if self.strict() || in_clause {
                self.labels.pop();
                return self.error_at(
                    self.token().span(),
                    "function declarations are not allowed here",
                );
            }
            let function_start = self.start();
            let next = self.peek()?;
            if next.kind == Kind::Star {
                self.labels.pop();
                return self.error_at(next.span(), "generator declarations are not allowed here");
            }
            self.enter(1)?;
            let function = self.function(function_start, FunctionType::FunctionDeclaration, false);
            self.leave(1);
            function.map(Statement::FunctionDeclaration)
        } else {
            self.enter(1)?;
            self.in_clause = in_clause;
            self.label_chain = Some(chain);
            let statement = self.statement();
            self.in_clause = false;
            self.leave(1);
            statement
        };
        self.jumps = jumps;
        self.labels.pop();
        let body = body?;
        let span = self.span_from(start);
        Ok(Statement::LabeledStatement(self.alloc(
            LabeledStatement {
                span,
                label: LabelIdentifier {
                    span: token.span(),
                    name: token.name,
                },
                body,
            },
        )?))
    }

    fn switch_statement(&mut self) -> Result<Statement<'a>> {
        let start = self.start();
        self.next()?;
        let discriminant = self.parenthesized_test()?;
        let block_start = self.start();
        self.expect(Kind::LBrace)?;
        let scope_id = self.enter_scope(ScopeFlags::empty(), block_start)?;
        self.enter(1)?;
        let jumps = self.jumps;
        self.jumps.in_breakable = true;
        let mut cases = self.vec();
        let mut default = false;
        let result: Result<()> = (|| {
            while !self.at(Kind::RBrace) {
                let case_start = self.start();
                let test = match self.kind() {
                    Kind::Case => {
                        self.next()?;
                        Some(self.expression(false)?)
                    }
                    Kind::Default => {
                        if default {
                            return self.error_at(
                                self.token().span(),
                                "duplicate default clause in switch",
                            );
                        }
                        default = true;
                        self.next()?;
                        None
                    }
                    _ => return self.unexpected(),
                };
                self.expect(Kind::Colon)?;
                let mut consequent = self.vec();
                while !matches!(self.kind(), Kind::Case | Kind::Default | Kind::RBrace) {
                    let statement = self.statement_list_item()?;
                    self.push(&mut consequent, statement)?;
                }
                let span = self.span_from(case_start);
                self.push(
                    &mut cases,
                    SwitchCase {
                        span,
                        test,
                        consequent,
                    },
                )?;
            }
            self.next()
        })();
        self.jumps = jumps;
        self.leave(1);
        self.exit_scope();
        result?;
        let span = self.span_from(start);
        Ok(Statement::SwitchStatement(self.alloc(SwitchStatement {
            span,
            discriminant,
            cases,
            scope_id: std::cell::Cell::new(Some(scope_id)),
        })?))
    }

    fn try_statement(&mut self) -> Result<Statement<'a>> {
        let start = self.start();
        self.next()?;
        let block = self.block_statement()?;
        let mut handler = None;
        if self.at(Kind::Catch) {
            let catch_start = self.start();
            self.next()?;
            let scope_id = self.enter_scope(ScopeFlags::CatchClause, catch_start)?;
            let result: Result<(Option<CatchParameter<'a>>, Box<'a, BlockStatement<'a>>)> =
                (|| {
                    let param = match self.eat(Kind::LParen)? {
                        true => {
                            let param_start = self.start();
                            let pattern = self.binding_pattern(Declare::CatchParameter)?;
                            if !matches!(pattern, BindingPattern::BindingIdentifier(_)) {
                                self.scopes.set_flag(scope_id, ScopeFlags::CatchPattern);
                            }
                            let budget = &mut *self.budget;
                            let mut seen = FxMap::default();
                            let mut found: Result<Option<Span>> = Ok(None);
                            pattern.bound_names(&mut |identifier| {
                                if matches!(found, Ok(None)) {
                                    let name = identifier.name;
                                    found = Self::remember(budget, &mut seen, name, ())
                                        .map(|old| old.map(|()| identifier.span));
                                }
                            });
                            if let Some(span) = found? {
                                return self.error_at(span, "duplicate catch parameter");
                            }
                            self.expect(Kind::RParen)?;
                            let span = self.span_from(param_start);
                            Some(CatchParameter { span, pattern })
                        }
                        false => None,
                    };
                    let body = self.block_statement()?;
                    Ok((param, body))
                })();
            self.exit_scope();
            let (param, body) = result?;
            let span = self.span_from(catch_start);
            handler = Some(self.alloc(CatchClause {
                span,
                param,
                body,
                scope_id: std::cell::Cell::new(Some(scope_id)),
            })?);
        }
        let finalizer = match self.eat(Kind::Finally)? {
            true => Some(self.block_statement()?),
            false => None,
        };
        if handler.is_none() && finalizer.is_none() {
            return self.unexpected();
        }
        let span = self.span_from(start);
        Ok(Statement::TryStatement(self.alloc(TryStatement {
            span,
            block,
            handler,
            finalizer,
        })?))
    }

    fn for_statement(&mut self) -> Result<Statement<'a>> {
        let start = self.start();
        self.next()?;
        let mut is_await = false;
        if self.at_word("await") && self.scope.r#await {
            self.next()?;
            is_await = true;
        } else if self.at(Kind::Ident) && self.token().name == "await" && self.scope.r#await {
            return self.error_at(
                self.token().span(),
                "keyword must not contain escaped characters",
            );
        }
        self.expect(Kind::LParen)?;
        let scope_id = self.enter_scope(ScopeFlags::empty(), start)?;
        let result = self.for_rest(start, is_await, scope_id);
        self.exit_scope();
        result
    }

    fn for_rest(&mut self, start: u32, is_await: bool, scope_id: ScopeId) -> Result<Statement<'a>> {
        let init_start = self.start();
        let token = self.token();
        // The head's declaration or expression.
        let mut declaration = None;
        let mut expression = None;
        let lexical_let = token.kind == Kind::Ident && self.at_word("let") && {
            let next = self.peek()?;
            matches!(next.kind, Kind::LBracket | Kind::LBrace | Kind::Ident)
                || (next.kind.is_keyword() && !matches!(next.kind, Kind::In | Kind::Instanceof))
        };
        if token.kind == Kind::Var || token.kind == Kind::Const || lexical_let {
            let kind = match token.kind {
                Kind::Var => VariableDeclarationKind::Var,
                Kind::Const => VariableDeclarationKind::Const,
                _ => VariableDeclarationKind::Let,
            };
            declaration = Some(self.variable_declaration(kind, true, false)?);
        } else if !self.at(Kind::Semi) {
            let starts_let = self.at_word("let");
            let starts_async = self.at_word("async") && {
                let next = self.peek()?;
                next.kind == Kind::Ident && next.name == "of" && !next.escaped
            };
            let head = self.expression_cover_for_head()?;
            if starts_let && self.at_word("of") {
                return self.error_at(
                    token.span(),
                    "the left-hand side of a for-of loop may not be 'let'",
                );
            }
            if starts_async && self.at_word("of") && !is_await {
                return self.error_at(
                    token.span(),
                    "the left-hand side of a for-of loop may not be 'async'",
                );
            }
            expression = Some(head);
        }
        let is_of = self.at_word("of");
        if is_await && !is_of {
            return self.unexpected();
        }
        if is_of || self.at(Kind::In) {
            let left = match (declaration, expression) {
                (Some(declaration), _) => {
                    if declaration.declarations.len() != 1 {
                        return self.error_at(
                            declaration.span,
                            "a for-in or for-of loop declares one binding",
                        );
                    }
                    let declarator = &declaration.declarations[0];
                    if let Some(init) = &declarator.init {
                        // Annex B lets `for (var x = e in o)` stand in sloppy code.
                        let annex_b = !is_of
                            && !self.strict()
                            && declaration.kind == VariableDeclarationKind::Var
                            && matches!(declarator.id, BindingPattern::BindingIdentifier(_));
                        if !annex_b {
                            return self.error_at(
                                init.span(),
                                "a for-in or for-of loop's declaration may not be initialized",
                            );
                        }
                    }
                    let mut declaration = declaration;
                    declaration.span.end = self.prev_end();
                    ForStatementLeft::VariableDeclaration(self.alloc(declaration)?)
                }
                (None, Some(expression)) => {
                    let target = match expression {
                        Expression::ObjectExpression(_) | Expression::ArrayExpression(_) => {
                            let target = self.assignment_pattern(expression)?;
                            self.cover = Cover::default();
                            target
                        }
                        other => {
                            if let Some((span, message)) = self.cover.first() {
                                return self.error_at(span, message);
                            }
                            self.simple_target(other, AssignmentOperator::Assign)?
                        }
                    };
                    ForStatementLeft::AssignmentTarget(target)
                }
                (None, None) => return self.unexpected(),
            };
            self.next()?;
            let right = match is_of {
                true => self.assign(false)?,
                false => self.expression(false)?,
            };
            self.expect(Kind::RParen)?;
            let body = self.loop_body()?;
            let span = self.span_from(start);
            let scope_id = std::cell::Cell::new(Some(scope_id));
            return Ok(match is_of {
                true => Statement::ForOfStatement(self.alloc(ForOfStatement {
                    span,
                    r#await: is_await,
                    left,
                    right,
                    body,
                    scope_id,
                })?),
                false => Statement::ForInStatement(self.alloc(ForInStatement {
                    span,
                    left,
                    right,
                    body,
                    scope_id,
                })?),
            });
        }
        if let Some((span, message)) = self.cover.first() {
            return self.error_at(span, message);
        }
        self.cover = Cover::default();
        let init = match (declaration, expression) {
            (Some(declaration), _) => {
                for declarator in &declaration.declarations {
                    let needs = declarator.kind == VariableDeclarationKind::Const
                        || !matches!(declarator.id, BindingPattern::BindingIdentifier(_));
                    if needs && declarator.init.is_none() {
                        return self
                            .error_at(declarator.id.span(), "missing initializer in declaration");
                    }
                }
                let mut declaration = declaration;
                declaration.span.end = self.prev_end();
                Some(ForStatementInit::VariableDeclaration(
                    self.alloc(declaration)?,
                ))
            }
            (None, Some(expression)) => Some(ForStatementInit::Expression(expression)),
            (None, None) => None,
        };
        let _ = init_start;
        self.expect(Kind::Semi)?;
        let test = match self.at(Kind::Semi) {
            true => None,
            false => Some(self.expression(false)?),
        };
        self.expect(Kind::Semi)?;
        let update = match self.at(Kind::RParen) {
            true => None,
            false => Some(self.expression(false)?),
        };
        self.expect(Kind::RParen)?;
        let body = self.loop_body()?;
        let span = self.span_from(start);
        Ok(Statement::ForStatement(self.alloc(ForStatement {
            span,
            init,
            test,
            update,
            body,
            scope_id: std::cell::Cell::new(Some(scope_id)),
        })?))
    }

    /// A `for` head's expression, without `in`, that may become a pattern; what is valid
    /// only as one stays pending in the cover.
    fn expression_cover_for_head(&mut self) -> Result<Expression<'a>> {
        let start = self.start();
        self.cover = Cover::default();
        let first = self.assign_cover(true)?;
        if !self.at(Kind::Comma) {
            return Ok(first);
        }
        if let Some((span, message)) = self.cover.first() {
            return self.error_at(span, message);
        }
        let mut expressions = self.vec();
        self.push(&mut expressions, first)?;
        while self.eat(Kind::Comma)? {
            let next = self.assign(true)?;
            self.push(&mut expressions, next)?;
        }
        let span = self.span_from(start);
        Ok(Expression::SequenceExpression(
            self.alloc(SequenceExpression { span, expressions })?,
        ))
    }
}
