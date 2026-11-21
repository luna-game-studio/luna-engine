//! Functions, arrows, methods and classes.

use bumpalo::boxed::Box as ArenaBox;

use super::expr::ArrowCover;
use super::*;

/// What a method is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum MethodKind {
    Method,
    Get,
    Set,
    Constructor,
    DerivedConstructor,
}

/// What the parser saves when it enters a function and restores when it leaves.
struct Saved<'a> {
    scope: Scope,
    jumps: Jumps,
    labels: usize,
    strict: bool,
    cover: Cover,
    yield_or_await: Option<Span>,
    await_identifier: Option<Span>,
    _marker: std::marker::PhantomData<&'a ()>,
}

impl<'a, 'b> Parser<'a, 'b> {
    fn save(&mut self) -> Saved<'a> {
        let saved = Saved {
            scope: self.scope,
            jumps: self.jumps,
            labels: self.labels.len(),
            strict: self.lex.strict,
            cover: std::mem::take(&mut self.cover),
            yield_or_await: self.yield_or_await.take(),
            await_identifier: self.await_identifier.take(),
            _marker: std::marker::PhantomData,
        };
        self.jumps = Jumps {
            labels_from: self.labels.len(),
            ..Jumps::default()
        };
        saved
    }

    fn restore(&mut self, saved: Saved<'a>) {
        self.scope = saved.scope;
        self.jumps = saved.jumps;
        self.labels.truncate(saved.labels);
        self.lex.strict = saved.strict;
        self.cover = saved.cover;
        self.yield_or_await = saved.yield_or_await;
        self.await_identifier = saved.await_identifier;
    }

    /// `function`, with `async` read before it when `is_async`; the token is `function`.
    pub(super) fn function(
        &mut self,
        start: u32,
        r#type: FunctionType,
        is_async: bool,
    ) -> Result<Box<'a, Function<'a>>> {
        let anonymous = std::mem::take(&mut self.anonymous_default);
        self.expect(Kind::Function)?;
        let generator = self.eat(Kind::Star)?;
        let declaration = r#type == FunctionType::FunctionDeclaration;
        let mut id = None;
        let name_token = self.token();
        if name_token.kind == Kind::Ident {
            if declaration {
                let what = match generator || is_async {
                    true => Declare::GeneratorOrAsync,
                    false => Declare::Function,
                };
                id = Some(self.binding_identifier(what)?);
            } else {
                // An expression's name is checked as its own body would check it.
                let outer = self.scope;
                self.scope.r#yield = generator;
                self.scope.r#await = is_async;
                self.scope.await_reserved = false;
                let checked = self.check_identifier(&name_token, true);
                self.scope = outer;
                checked?;
                self.next()?;
            }
        } else if declaration && !anonymous {
            return self.unexpected();
        }
        let saved = self.save();
        let mut flags = ScopeFlags::Function;
        if generator {
            flags.insert(ScopeFlags::Generator);
        }
        if is_async {
            flags.insert(ScopeFlags::Async);
        }
        let scope_id = self.enter_scope(flags, start)?;
        if !declaration && name_token.kind == Kind::Ident {
            let binding =
                self.bind_name(name_token.name, name_token.span(), Declare::FunctionName)?;
            id = Some(binding);
        }
        self.scope = Scope {
            r#yield: generator,
            r#await: is_async,
            r#return: true,
            new_target: true,
            in_function: true,
            ..Scope::default()
        };
        let result = self.function_rest(
            start,
            scope_id,
            FormalParameterKind::FormalParameter,
            id.as_ref().map(|id| (id.name, id.span)),
        );
        self.restore(saved);
        let (params, body) = result?;
        let span = self.span_from(start);
        self.alloc(Function {
            span,
            r#type,
            id,
            generator,
            r#async: is_async,
            params,
            body: Some(body),
            scope_id: std::cell::Cell::new(Some(scope_id)),
        })
    }

    /// The parameters and the body of a function whose scope is entered, which this leaves.
    fn function_rest(
        &mut self,
        start: u32,
        scope_id: ScopeId,
        kind: FormalParameterKind,
        name: Option<(&'a str, Span)>,
    ) -> Result<(Box<'a, FormalParameters<'a>>, Box<'a, FunctionBody<'a>>)> {
        self.enter(FUNCTION_UNITS)?;
        let params = self.formal_parameters(kind)?;
        let body = self.function_body(scope_id, &params, name, kind)?;
        self.leave(FUNCTION_UNITS);
        let _ = start;
        self.exit_scope();
        Ok((params, body))
    }

    /// `( parameters )`.
    fn formal_parameters(
        &mut self,
        kind: FormalParameterKind,
    ) -> Result<Box<'a, FormalParameters<'a>>> {
        let start = self.start();
        self.expect(Kind::LParen)?;
        self.scope.in_parameters = true;
        let (items, rest) = self.parameter_list(Kind::RParen)?;
        self.scope.in_parameters = false;
        self.expect(Kind::RParen)?;
        let span = self.span_from(start);
        self.alloc(FormalParameters {
            span,
            kind,
            items,
            rest,
        })
    }

    /// Parameters up to `end`, which is left.
    pub(super) fn parameter_list(
        &mut self,
        end: Kind,
    ) -> Result<(
        Vec<'a, FormalParameter<'a>>,
        Option<Box<'a, FormalParameterRest<'a>>>,
    )> {
        let mut items = self.vec();
        let mut rest = None;
        while !self.at(end) {
            let start = self.start();
            if self.eat(Kind::Ellipsis)? {
                let argument = self.binding_pattern(Declare::Parameter)?;
                let span = self.span_from(start);
                if self.at(Kind::Eq) {
                    return self.error_at(
                        self.token().span(),
                        "a rest parameter may not have a default",
                    );
                }
                rest = Some(self.alloc(FormalParameterRest {
                    span,
                    rest: BindingRestElement { span, argument },
                })?);
                if !self.at(end) {
                    return self.error_at(span, "a rest parameter must be last");
                }
                break;
            }
            let pattern = self.binding_pattern(Declare::Parameter)?;
            let initializer = match self.eat(Kind::Eq)? {
                true => {
                    self.enter(1)?;
                    let value = self.assign(false)?;
                    self.leave(1);
                    Some(self.alloc(value)?)
                }
                false => None,
            };
            let span = self.span_from(start);
            self.push(
                &mut items,
                FormalParameter {
                    span,
                    pattern,
                    initializer,
                },
            )?;
            if !self.at(end) {
                self.expect(Kind::Comma)?;
            }
        }
        Ok((items, rest))
    }

    /// `{ body }`: its directives, the checks strictness makes of the name and the
    /// parameters, and its statements.
    fn function_body(
        &mut self,
        scope_id: ScopeId,
        params: &FormalParameters<'a>,
        name: Option<(&'a str, Span)>,
        kind: FormalParameterKind,
    ) -> Result<Box<'a, FunctionBody<'a>>> {
        let start = self.start();
        if !self.at(Kind::LBrace) {
            return self.unexpected();
        }
        self.next()?;
        let was_strict = self.strict();
        let mut directives = self.vec();
        let use_strict = self.directives(&mut directives)?;
        let simple = params.is_simple_parameter_list();
        if use_strict && !simple {
            return self.error_at(
                self.span_from(start),
                "\"use strict\" not allowed in function with default or destructuring parameter",
            );
        }
        if self.strict() {
            self.scopes.set_flag(scope_id, ScopeFlags::StrictMode);
        }
        self.check_parameters(params, name, kind, !was_strict && self.strict())?;
        let body_scope = !simple;
        if body_scope {
            self.enter_scope(ScopeFlags::FunctionBody, start)?;
        }
        let mut statements = self.vec();
        while !self.at(Kind::RBrace) {
            let statement = self.statement_list_item()?;
            self.push(&mut statements, statement)?;
        }
        self.next()?;
        if body_scope {
            self.exit_scope();
        }
        let span = self.span_from(start);
        self.alloc(FunctionBody {
            span,
            directives,
            statements,
        })
    }

    /// The checks of a function's name and parameters that depend on its strictness: in
    /// strict code no `eval`, `arguments` or word strict code reserves, and duplicates only
    /// in sloppy functions with plain parameters. `again` says whether the body's directive
    /// made the function strict after they were read.
    fn check_parameters(
        &mut self,
        params: &FormalParameters<'a>,
        name: Option<(&'a str, Span)>,
        kind: FormalParameterKind,
        again: bool,
    ) -> Result<()> {
        let strict = self.strict();
        if again
            && let Some((name, span)) = name
            && (matches!(name, "eval" | "arguments") || expr::is_strict_reserved(name))
        {
            return self.error_at(span, "invalid function name in strict code");
        }
        let unique = strict
            || !params.is_simple_parameter_list()
            || kind != FormalParameterKind::FormalParameter;
        let budget = &mut *self.budget;
        let mut seen = FxMap::default();
        let mut found: Result<Option<(Span, &str)>> = Ok(None);
        let mut check = |identifier: &BindingIdentifier<'a>| {
            let (name, span) = (identifier.name, identifier.span);
            if !matches!(found, Ok(None)) {
                return;
            }
            if again && (matches!(name, "eval" | "arguments") || expr::is_strict_reserved(name)) {
                found = Ok(Some((span, "invalid argument name in strict code")));
            } else if unique {
                found = match Self::remember(budget, &mut seen, name, ()) {
                    Ok(Some(())) => Ok(Some((
                        span,
                        "duplicate argument names not allowed in this context",
                    ))),
                    Ok(None) => Ok(None),
                    Err(error) => Err(error),
                };
            }
        };
        for item in &params.items {
            item.pattern.bound_names(&mut check);
        }
        if let Some(rest) = &params.rest {
            rest.rest.argument.bound_names(&mut check);
        }
        match found? {
            Some((span, message)) => self.error_at(span, message),
            None => Ok(()),
        }
    }

    /// A method's parameters and body, with its prefixes and key read.
    pub(super) fn method(
        &mut self,
        start: u32,
        kind: MethodKind,
        is_async: bool,
        generator: bool,
        r#static: bool,
    ) -> Result<Box<'a, Function<'a>>> {
        let _ = r#static;
        let saved = self.save();
        let mut flags = ScopeFlags::Function | ScopeFlags::Method;
        match kind {
            MethodKind::Get => flags.insert(ScopeFlags::GetAccessor),
            MethodKind::Set => flags.insert(ScopeFlags::SetAccessor),
            MethodKind::Constructor | MethodKind::DerivedConstructor => {
                flags.insert(ScopeFlags::Constructor)
            }
            MethodKind::Method => {}
        }
        if generator {
            flags.insert(ScopeFlags::Generator);
        }
        if is_async {
            flags.insert(ScopeFlags::Async);
        }
        let params_start = self.start();
        let scope_id = self.enter_scope(flags, params_start)?;
        self.scope = Scope {
            r#yield: generator,
            r#await: is_async,
            r#return: true,
            new_target: true,
            super_property: true,
            super_call: kind == MethodKind::DerivedConstructor,
            in_function: true,
            ..Scope::default()
        };
        let result = self.function_rest(
            start,
            scope_id,
            FormalParameterKind::UniqueFormalParameters,
            None,
        );
        self.restore(saved);
        let (params, body) = result?;
        let count = params.items.len() + usize::from(params.rest.is_some());
        match kind {
            MethodKind::Get if count != 0 => {
                return self.error_at(params.span, "a getter takes no parameters");
            }
            MethodKind::Set if count != 1 || params.rest.is_some() => {
                return self.error_at(params.span, "a setter takes exactly one parameter");
            }
            _ => {}
        }
        let span = Span::new(params_start, self.prev_end());
        self.alloc(Function {
            span,
            r#type: FunctionType::FunctionExpression,
            id: None,
            generator,
            r#async: is_async,
            params,
            body: Some(body),
            scope_id: std::cell::Cell::new(Some(scope_id)),
        })
    }

    /// An arrow from what a cover read as its parameters; the token is `=>`.
    pub(super) fn arrow_from_cover(&mut self, cover: ArrowCover<'a>) -> Result<Expression<'a>> {
        let ArrowCover {
            start,
            items,
            rest,
            scopes,
            references,
            is_async,
        } = cover;
        let outer_scope = self.scopes.current;
        let mut flags = ScopeFlags::Function | ScopeFlags::Arrow;
        if is_async {
            flags.insert(ScopeFlags::Async);
        }
        let scope_id = self.enter_scope(flags, start)?;
        self.scopes
            .move_into(outer_scope, scope_id, (scopes, references, start));
        let saved = self.save();
        // An arrow's parameters are checked as its own: `await` is reserved in an async
        // arrow's, `yield` as in the code around.
        self.scope.r#await = is_async || saved.scope.r#await;
        let params_start = start;
        let mut params_items = self.vec();
        for item in items {
            let item_start = item.span().start;
            let pattern = self.convert_binding_pattern(item)?;
            let (pattern, initializer) = match pattern {
                BindingPattern::AssignmentPattern(assignment) => {
                    let assignment = ArenaBox::into_inner(assignment);
                    (assignment.left, Some(self.alloc(assignment.right)?))
                }
                pattern => (pattern, None),
            };
            let span = Span::new(item_start, self.prev_end());
            self.push(
                &mut params_items,
                FormalParameter {
                    span,
                    pattern,
                    initializer,
                },
            )?;
        }
        let rest = match rest {
            None => None,
            Some((target, span)) => {
                let argument = self.convert_binding_pattern(target)?;
                if matches!(argument, BindingPattern::AssignmentPattern(_)) {
                    return self.error_at(span, "a rest parameter may not have a default");
                }
                Some(self.alloc(FormalParameterRest {
                    span,
                    rest: BindingRestElement { span, argument },
                })?)
            }
        };
        let params_span = Span::new(params_start, self.prev_end());
        // An `await` named in the parameters is in any cover around the arrow too.
        let named_await = self.await_identifier.take();
        let params = self.alloc(FormalParameters {
            span: params_span,
            kind: FormalParameterKind::ArrowFormalParameters,
            items: params_items,
            rest,
        })?;
        self.expect(Kind::Arrow)?;
        self.scope = Scope {
            r#yield: false,
            r#await: is_async,
            await_reserved: false,
            r#return: true,
            new_target: saved.scope.new_target,
            super_property: saved.scope.super_property,
            super_call: saved.scope.super_call,
            no_arguments: saved.scope.no_arguments,
            in_parameters: false,
            in_function: true,
        };
        self.enter(FUNCTION_UNITS)?;
        let result = self.arrow_body(scope_id, &params);
        self.leave(FUNCTION_UNITS);
        self.exit_scope();
        let mut saved = saved;
        saved.await_identifier = saved.await_identifier.or(named_await);
        self.restore(saved);
        let body = result?;
        let span = self.span_from(start);
        Ok(Expression::ArrowFunctionExpression(self.alloc(
            ArrowFunctionExpression {
                span,
                r#async: is_async,
                params,
                body,
                scope_id: std::cell::Cell::new(Some(scope_id)),
            },
        )?))
    }

    fn arrow_body(
        &mut self,
        scope_id: ScopeId,
        params: &FormalParameters<'a>,
    ) -> Result<ArrowFunctionBody<'a>> {
        if self.at(Kind::LBrace) {
            let body = self.function_body(
                scope_id,
                params,
                None,
                FormalParameterKind::ArrowFormalParameters,
            )?;
            return Ok(ArrowFunctionBody::FunctionBody(body));
        }
        self.check_parameters(
            params,
            None,
            FormalParameterKind::ArrowFormalParameters,
            false,
        )?;
        let expression = self.assign(false)?;
        Ok(ArrowFunctionBody::Expression(expression))
    }

    /// `class`, at the keyword.
    pub(super) fn class(&mut self, r#type: ClassType) -> Result<Box<'a, Class<'a>>> {
        let start = self.start();
        self.expect(Kind::Class)?;
        let outer_strict = self.lex.strict;
        self.lex.strict = true;
        let result = self.class_rest(start, r#type);
        self.lex.strict = outer_strict;
        result
    }

    fn class_rest(&mut self, start: u32, r#type: ClassType) -> Result<Box<'a, Class<'a>>> {
        let anonymous = std::mem::take(&mut self.anonymous_default);
        let name = match self.token().kind {
            Kind::Ident if !self.at_word("extends") || self.token().escaped => {
                let token = self.token();
                self.check_binding_name(&token)?;
                self.next()?;
                Some(token)
            }
            _ => None,
        };
        let declaration = r#type == ClassType::ClassDeclaration;
        if name.is_none() && declaration && !anonymous {
            return self.unexpected();
        }
        let outer_binding = match (declaration, name) {
            (true, Some(token)) => {
                Some(self.bind_name(token.name, token.span(), Declare::Class)?)
            }
            _ => None,
        };
        self.enter(FUNCTION_UNITS)?;
        let scope_id = self.enter_scope(ScopeFlags::Class | ScopeFlags::StrictMode, start)?;
        let inner = match name {
            Some(token) => Some(self.bind_name(token.name, token.span(), Declare::ClassName)?),
            None => None,
        };
        let id = outer_binding.or(inner);
        let heritage = match self.eat(Kind::Extends)? {
            true => {
                self.enter(1)?;
                let expression = self.left_hand_side()?;
                self.leave(1);
                Some(ClassHeritage { expression })
            }
            false => None,
        };
        let body = self.class_body(heritage.is_some())?;
        self.exit_scope();
        self.leave(FUNCTION_UNITS);
        let span = self.span_from(start);
        self.alloc(Class {
            span,
            r#type,
            id,
            heritage,
            body,
            scope_id: std::cell::Cell::new(Some(scope_id)),
        })
    }

    /// A class's name, which strict code checks.
    fn check_binding_name(&mut self, token: &Token<'a>) -> Result<()> {
        self.check_identifier(token, true)?;
        if token.name == "let" {
            return self.error_at(token.span(), "a lexical binding may not be named 'let'");
        }
        Ok(())
    }

    fn class_body(&mut self, derived: bool) -> Result<Box<'a, ClassBody<'a>>> {
        let start = self.start();
        self.expect(Kind::LBrace)?;
        let privates = ClassPrivates {
            declared: FxMap::default(),
            referred: self.vec(),
        };
        self.arena.push(self.budget, &mut self.classes, privates)?;
        let mut body = self.vec();
        let mut constructor = false;
        let result: Result<()> = (|| {
            while !self.at(Kind::RBrace) {
                if self.eat(Kind::Semi)? {
                    continue;
                }
                let element = self.class_element(derived, &mut constructor)?;
                self.push(&mut body, element)?;
            }
            Ok(())
        })();
        let privates = self.classes.pop().expect("the class's privates");
        result?;
        self.next()?;
        // Every private name referred to must be declared here or by a class around.
        for (name, span) in privates.referred {
            if privates.declared.contains_key(name) {
                continue;
            }
            match self.classes.last_mut() {
                Some(outer) => self
                    .arena
                    .push(self.budget, &mut outer.referred, (name, span))?,
                None => {
                    if !self.context.private.is_some_and(|has| has(name)) {
                        return self.error_at(
                            span,
                            format!("undefined private field '#{}'", shorten(name)),
                        );
                    }
                }
            }
        }
        let span = self.span_from(start);
        self.alloc(ClassBody { span, body })
    }

    fn class_element(&mut self, derived: bool, constructor: &mut bool) -> Result<ClassElement<'a>> {
        let start = self.start();
        let mut is_static = false;
        if self.at_word("static") {
            let next = self.peek()?;
            if !matches!(
                next.kind,
                Kind::LParen | Kind::Eq | Kind::Semi | Kind::RBrace
            ) {
                self.next()?;
                is_static = true;
                if self.at(Kind::LBrace) {
                    return self.static_block(start);
                }
            }
        }
        let (kind, is_async, generator) = self.method_prefix()?;
        let key_token = self.token();
        let (key, computed) = self.property_key()?;
        let private = matches!(key, PropertyKey::PrivateIdentifier(_));
        let name = match (&key, computed) {
            (_, true) => None,
            (PropertyKey::StaticIdentifier(it), _) => Some(it.name),
            (PropertyKey::PrivateIdentifier(it), _) => Some(it.name),
            (PropertyKey::Expression(Expression::StringLiteral(it)), _) => {
                std::str::from_utf8(it.raw).ok()
            }
            _ => None,
        };
        if private && name == Some("constructor") {
            return self.error_at(key.span(), "class element may not be named '#constructor'");
        }
        let is_method =
            kind != PropertyKind::Init || is_async || generator || self.at(Kind::LParen);
        if !is_method {
            // A field.
            if name == Some("constructor") || (is_static && name == Some("prototype") && !private) {
                return self.error_at(key.span(), "invalid field name");
            }
            if let Some(name) = name.filter(|_| private) {
                self.declare_private(name, is_static, 3, key.span())?;
            }
            let _ = key_token;
            let field_scope = self.start();
            let saved = self.save();
            let scope_id = self.enter_scope(
                ScopeFlags::FieldInitializer | ScopeFlags::Function | ScopeFlags::Method,
                field_scope,
            )?;
            self.scope = Scope {
                new_target: true,
                super_property: true,
                no_arguments: true,
                in_function: true,
                ..Scope::default()
            };
            let value = match self.eat(Kind::Eq)? {
                true => {
                    self.enter(FUNCTION_UNITS)?;
                    let value = self.assign(false);
                    self.leave(FUNCTION_UNITS);
                    Some(value)
                }
                false => None,
            };
            self.exit_scope();
            self.restore(saved);
            let value = value.transpose()?;
            self.semicolon()?;
            let span = self.span_from(start);
            return Ok(ClassElement::PropertyDefinition(self.alloc(
                PropertyDefinition {
                    span,
                    key,
                    value,
                    computed,
                    r#static: is_static,
                    scope_id: std::cell::Cell::new(Some(scope_id)),
                },
            )?));
        }
        let is_constructor = !is_static && !computed && !private && name == Some("constructor");
        let method_kind = match kind {
            PropertyKind::Get => MethodKind::Get,
            PropertyKind::Set => MethodKind::Set,
            PropertyKind::Init if is_constructor && derived => MethodKind::DerivedConstructor,
            PropertyKind::Init if is_constructor => MethodKind::Constructor,
            PropertyKind::Init => MethodKind::Method,
        };
        if is_constructor {
            if kind != PropertyKind::Init || is_async || generator {
                return self.error_at(key.span(), "invalid constructor");
            }
            if *constructor {
                return self.error_at(key.span(), "a class may only have one constructor");
            }
            *constructor = true;
        }
        if is_static && !computed && !private && name == Some("prototype") {
            return self.error_at(key.span(), "a static method may not be named 'prototype'");
        }
        if let Some(name) = name.filter(|_| private) {
            let accessor = match kind {
                PropertyKind::Get => 1,
                PropertyKind::Set => 2,
                PropertyKind::Init => 3,
            };
            self.declare_private(name, is_static, accessor, key.span())?;
        }
        let value = self.method(start, method_kind, is_async, generator, is_static)?;
        let span = self.span_from(start);
        let kind = match method_kind {
            MethodKind::Constructor | MethodKind::DerivedConstructor => {
                MethodDefinitionKind::Constructor
            }
            MethodKind::Get => MethodDefinitionKind::Get,
            MethodKind::Set => MethodDefinitionKind::Set,
            MethodKind::Method => MethodDefinitionKind::Method,
        };
        Ok(ClassElement::MethodDefinition(self.alloc(
            MethodDefinition {
                span,
                key,
                value,
                kind,
                computed,
                r#static: is_static,
            },
        )?))
    }

    /// Declares a private name: a second declaration is an error but for a getter and a
    /// setter of one placement.
    fn declare_private(
        &mut self,
        name: &'a str,
        is_static: bool,
        accessor: u8,
        span: Span,
    ) -> Result<()> {
        let class = self.classes.last_mut().expect("inside a class");
        match class.declared.get_mut(name) {
            Some((other_static, other)) => {
                let pair = *other_static == is_static
                    && (*other | accessor) == 3
                    && *other != 3
                    && accessor != 3;
                if !pair {
                    let message = format!("duplicate private name '#{}'", shorten(name));
                    return self.error_at(span, message);
                }
                *other = 3;
                Ok(())
            }
            None => {
                Self::remember(
                    self.budget,
                    &mut class.declared,
                    name,
                    (is_static, accessor),
                )?;
                Ok(())
            }
        }
    }

    fn static_block(&mut self, start: u32) -> Result<ClassElement<'a>> {
        let saved = self.save();
        let scope_id = self.enter_scope(ScopeFlags::ClassStaticBlock, start)?;
        self.scope = Scope {
            await_reserved: true,
            new_target: true,
            super_property: true,
            no_arguments: true,
            in_function: true,
            ..Scope::default()
        };
        let result: Result<Vec<'a, Statement<'a>>> = (|| {
            self.enter(FUNCTION_UNITS)?;
            self.expect(Kind::LBrace)?;
            let mut body = self.vec();
            while !self.at(Kind::RBrace) {
                let statement = self.statement_list_item()?;
                self.push(&mut body, statement)?;
            }
            self.next()?;
            self.leave(FUNCTION_UNITS);
            Ok(body)
        })();
        self.exit_scope();
        self.restore(saved);
        let body = result?;
        let span = self.span_from(start);
        Ok(ClassElement::StaticBlock(self.alloc(StaticBlock {
            span,
            body,
            scope_id: std::cell::Cell::new(Some(scope_id)),
        })?))
    }

    /// The parameters or the body of a function made from text: the whole text is one or
    /// the other, as a function expression's.
    pub(super) fn function_from_text(
        &mut self,
        goal: Goal,
        kind: FunctionKind,
        body: &mut Vec<'a, Statement<'a>>,
    ) -> Result<()> {
        let generator = matches!(kind, FunctionKind::Generator | FunctionKind::AsyncGenerator);
        let is_async = matches!(kind, FunctionKind::Async | FunctionKind::AsyncGenerator);
        let scope_id = self.scopes.current;
        self.scope = Scope {
            r#yield: generator,
            r#await: is_async,
            r#return: true,
            new_target: true,
            in_function: true,
            ..Scope::default()
        };
        let start = self.start();
        let (items, rest, function_body) = match goal {
            Goal::FunctionParameters { .. } => {
                self.scope.in_parameters = true;
                let (items, rest) = self.parameter_list(Kind::Eof)?;
                self.scope.in_parameters = false;
                (items, rest, None)
            }
            _ => {
                let body_start = self.start();
                let mut directives = self.vec();
                if self.directives(&mut directives)? {
                    self.scopes.set_flag(scope_id, ScopeFlags::StrictMode);
                }
                let mut statements = self.vec();
                while !self.at(Kind::Eof) {
                    let statement = self.statement_list_item()?;
                    self.push(&mut statements, statement)?;
                }
                let span = self.span_from(body_start);
                let function_body = self.alloc(FunctionBody {
                    span,
                    directives,
                    statements,
                })?;
                (self.vec(), None, Some(function_body))
            }
        };
        let span = self.span_from(start);
        let params = self.alloc(FormalParameters {
            span,
            kind: FormalParameterKind::FormalParameter,
            items,
            rest,
        })?;
        let function = self.alloc(Function {
            span,
            r#type: FunctionType::FunctionExpression,
            id: None,
            generator,
            r#async: is_async,
            params,
            body: function_body,
            scope_id: std::cell::Cell::new(Some(scope_id)),
        })?;
        let expression = Expression::FunctionExpression(function);
        let statement = self.alloc(ExpressionStatement { span, expression })?;
        self.push(body, Statement::ExpressionStatement(statement))
    }
}
