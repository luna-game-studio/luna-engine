//! Functions: their parameters, `arguments`, what they capture, and `try` statements.

use crate::syntax::ast::*;
use crate::syntax::ast::{GetSpan, Span};
use crate::syntax::scope::{ScopeFlags, ScopeId, SymbolFlags, SymbolId};

use super::{Compiled, Compiler, Control, Func, Loc, Outer, Var, utf16};
use crate::bytecode::{Builder, Code, CodeKind, Constant, Globals, Op, Reg};
use crate::string::JsString;

/// What a function runs.
pub(super) enum Body<'a, 'b> {
    Statements(&'b FunctionBody<'a>),
    /// An arrow's expression, whose value it returns.
    Expression(&'b Expression<'a>),
}

/// A function to compile.
pub(super) struct Definition<'a, 'b> {
    pub(super) kind: CodeKind,
    pub(super) scope: ScopeId,
    pub(super) params: &'b FormalParameters<'a>,
    pub(super) body: Body<'a, 'b>,
    /// The source `toString` gives.
    pub(super) span: Span,
    /// The function's name, in UTF-16 code units: a string key gives it as it is.
    pub(super) name: &'b [u16],
    /// The name a function expression binds inside itself.
    pub(super) id: Option<&'b BindingIdentifier<'a>>,
}

impl<'a> Compiler<'a, '_> {
    /// For each function that is not an arrow, by its scope: whether it or an arrow in it
    /// names `arguments`.
    pub(super) fn functions_naming_arguments(&self) -> Vec<ScopeId> {
        let scoping = self.scoping();
        let owner = |(_, from): (_, ScopeId)| {
            let owns = |scope: &ScopeId| {
                let flags = scoping.scope_flags(*scope);
                flags.contains(ScopeFlags::Function) && !flags.contains(ScopeFlags::Arrow)
            };
            scoping.ancestors(from).find(owns)
        };
        let mut owners: Vec<ScopeId> = self.naming_arguments().filter_map(owner).collect();
        // An eval may name it too.
        let owns = |scope: &ScopeId| {
            let flags = scoping.scope_flags(*scope);
            flags.contains(ScopeFlags::Function) && !flags.contains(ScopeFlags::Arrow)
        };
        let calls = self.eval_calls.values();
        owners.extend(calls.filter_map(|call| scoping.ancestors(*call).find(owns)));
        owners
    }

    /// The references to `arguments` that no function but arrows is around.
    pub(super) fn functions_naming_arguments_at_top(
        &self,
    ) -> Vec<crate::syntax::scope::ReferenceId> {
        let scoping = self.scoping();
        let owned = |from: ScopeId| {
            scoping.ancestors(from).any(|scope| {
                let flags = scoping.scope_flags(scope);
                flags.contains(ScopeFlags::Function) && !flags.contains(ScopeFlags::Arrow)
            })
        };
        let references = self.naming_arguments();
        references
            .filter(|(_, from)| !owned(*from))
            .map(|(reference, _)| reference)
            .collect()
    }

    /// The references to `arguments` that no declaration binds, each with its scope.
    fn naming_arguments(
        &self,
    ) -> impl Iterator<Item = (crate::syntax::scope::ReferenceId, ScopeId)> + 'a {
        let references = self.scoping().references();
        references.filter_map(|(id, reference)| {
            let unbound = reference.symbol_id().is_none() && !reference.removed;
            (unbound && reference.name == "arguments").then_some((id, reference.scope))
        })
    }

    /// The register of this function that holds the variable reference of `outer`, a
    /// binding of a function around it.
    pub(super) fn capture(&mut self, outer: Outer) -> Reg {
        let f = self.f();
        if let Some(register) = f.captured.get(&outer) {
            return *register;
        }
        let register = f.b.late_register();
        f.b.emit_first(Op::GetCapture, &[register, f.captures.len() as u32]);
        f.captures.push((outer, register));
        f.captured.insert(outer, register);
        register
    }

    /// The register of the function being compiled that holds the variable reference of
    /// `outer`, which a function nested in it captures.
    pub(super) fn cell_of(&mut self, outer: Outer) -> Reg {
        let here = self.f().scope;
        match outer {
            Outer::Symbol(symbol) => {
                let scope = self.scoping().symbol_scope_id(symbol);
                match self.locs[symbol.index()] {
                    Some(Loc::Cell(cell)) if self.scoping().function_scope(scope) == here => cell,
                    _ => self.capture(outer),
                }
            }
            Outer::Arguments(scope) if scope == here => self
                .f()
                .arguments
                .expect("the function has its own arguments"),
            Outer::Arguments(_) => self.capture(outer),
            Outer::Hidden(id) => self.hidden(id),
        }
    }

    /// Keeps the value in `register` of the function being compiled as a hidden value.
    pub(super) fn hide(&mut self, register: Reg) -> u32 {
        let scope = self.f().scope;
        self.hidden.push((scope, register));
        self.hidden.len() as u32 - 1
    }

    /// The register of the function being compiled that holds the hidden value `id`.
    pub(super) fn hidden(&mut self, id: u32) -> Reg {
        let (scope, register) = self.hidden[id as usize];
        match scope == self.f().scope {
            true => register,
            false => self.capture(Outer::Hidden(id)),
        }
    }

    /// The function nearest the code being compiled that is not an arrow: what `this`,
    /// `super` and `new.target` are those of.
    pub(super) fn this_function(&self) -> usize {
        // An eval's code has those of its caller, which its hidden values hold.
        let own = |f: &Func| !f.kind.is_arrow() || f.kind == CodeKind::Eval;
        let index = self.funcs.iter().rposition(own);
        index.expect("the script is not an arrow")
    }

    /// Loads `this` into `dst`: in a derived class's constructor, from the variable
    /// reference that `super()` binds.
    pub(super) fn load_this(&mut self, dst: Reg) {
        let index = self.this_function();
        match self.funcs[index].this_cell {
            Some(id) => {
                let cell = self.hidden(id);
                let name = self.name_const("this");
                self.emit(Op::LoadRefChecked, &[dst, cell, name]);
            }
            None => self.emit(Op::LoadThis, &[dst]),
        }
    }

    /// A register that holds the method `super` refers to in the code being compiled.
    pub(super) fn super_function(&mut self) -> Reg {
        let index = self.this_function();
        if let Some(id) = self.funcs[index].callee {
            return self.hidden(id);
        }
        if index + 1 == self.funcs.len() {
            let register = self.temp();
            self.emit(Op::LoadCallee, &[register]);
            return register;
        }
        let id = match self.funcs[index].callee {
            Some(id) => id,
            None => {
                let f = &mut self.funcs[index];
                let register = f.b.late_register();
                f.b.emit_first(Op::LoadCallee, &[register]);
                let scope = f.scope;
                self.hidden.push((scope, register));
                let id = self.hidden.len() as u32 - 1;
                self.funcs[index].callee = Some(id);
                id
            }
        };
        self.hidden(id)
    }

    /// How the code being compiled reaches `arguments`, when a function around it has one,
    /// and that function's scope.
    pub(super) fn arguments_binding(&mut self) -> Option<(Var, ScopeId)> {
        let owner = self.funcs.iter().rev().find(|f| !f.kind.is_arrow())?;
        if owner.scope == self.scoping().root_scope_id() {
            // A script's or a module's top level: `arguments` is a global's name there.
            return None;
        }
        let scope = owner.scope;
        let var = Var::Cell(match scope == self.f().scope {
            true => self
                .f()
                .arguments
                .expect("the function has its own arguments"),
            false => self.capture(Outer::Arguments(scope)),
        });
        Some((var, scope))
    }

    /// Compiles a function and leaves its function object in `dst`.
    pub(super) fn closure(&mut self, definition: Definition<'a, '_>, dst: Reg) -> Compiled {
        let labels = std::mem::take(&mut self.labels);
        let compiled = self.function(&definition);
        self.labels = labels;
        let (code, captures) = compiled?;
        self.emit_closure(code, captures, dst);
        Ok(())
    }

    /// Makes the function object of `code` in `dst`, with the variable references and
    /// hidden values it captures.
    pub(super) fn emit_closure(
        &mut self,
        code: crate::heap::Ref<Code>,
        captures: Vec<Outer>,
        dst: Reg,
    ) {
        let constant = self.f().b.constant(Constant::Code(code));
        self.emit(Op::Closure, &[dst, constant]);
        for outer in captures {
            let cell = self.cell_of(outer);
            self.emit(Op::Capture, &[dst, cell]);
        }
    }

    /// Compiles a function the source has no syntax of its own for, such as a class's
    /// default constructor or the initializer of its fields: `body` emits all of its code.
    /// It runs in `scope`, strict.
    pub(super) fn synthetic(
        &mut self,
        scope: ScopeId,
        kind: CodeKind,
        name: &[u16],
        span: Span,
        body: impl FnOnce(&mut Self) -> Compiled,
    ) -> Compiled<(crate::heap::Ref<Code>, Vec<Outer>)> {
        let labels = std::mem::take(&mut self.labels);
        self.funcs.push(Func::new(scope, true, kind));
        let compiled = body(self);
        let Func { b, captures, .. } = self.funcs.pop().expect("the function");
        self.labels = labels;
        compiled?;
        let assembled = b.assemble(span.start);
        let name = JsString::from_utf16(&mut self.rt.heap, name);
        let code = self.code(Code {
            bytes: assembled.bytes,
            constants: assembled.constants,
            registers: assembled.registers,
            params: 0,
            length: 0,
            all_args: kind == CodeKind::DerivedConstructor,
            handlers: assembled.handlers,
            positions: assembled.positions,
            feedback: assembled.feedback,
            callees: assembled.callees,
            strict: true,
            kind,
            name,
            source: self.source.clone(),
            span: (span.start, span.end),
            globals: Globals::default(),
            ic: Default::default(),
            insns: Default::default(),
            starts: Default::default(),
        })?;
        let captures = captures.into_iter().map(|(outer, _)| outer).collect();
        Ok((code, captures))
    }

    /// Calls the instance initializer of the class constructor in `function`, if it has one,
    /// on the object in `this`: what gives a new instance its fields.
    pub(super) fn initialize_fields(&mut self, function: Reg, this: Reg) {
        let (fields, skip) = (self.temp(), self.label());
        self.emit(Op::GetFields, &[fields, function]);
        self.jump(Op::JumpIfNullish, Some(fields), skip);
        self.emit(Op::Call, &[fields, fields, this, fields, 0]);
        self.bind(skip);
    }

    /// Compiles a function to its code and what it captures, in the order it numbers them.
    pub(super) fn function(
        &mut self,
        definition: &Definition<'a, '_>,
    ) -> Compiled<(crate::heap::Ref<Code>, Vec<Outer>)> {
        let Definition {
            kind,
            scope,
            params,
            span,
            ..
        } = *definition;
        let strict = self.scoping().scope_flags(scope).is_strict_mode();
        self.funcs.push(Func::new(scope, strict, kind));

        // The arguments arrive in the first registers, one for each parameter.
        let count = params.items.len() as u32;
        (0..count).for_each(|_| _ = self.temp());
        match kind {
            // A base class's instance gets its fields before the parameters are bound.
            CodeKind::BaseConstructor => {
                let mark = self.f().b.top;
                let (function, this) = (self.temp(), self.temp());
                self.emit(Op::LoadCallee, &[function]);
                self.emit(Op::LoadThis, &[this]);
                self.initialize_fields(function, this);
                self.f().b.top = mark;
            }
            // What the call gives, and what settles it, before the parameters are bound.
            kind if kind.is_async() => self.emit(Op::AsyncStart, &[]),
            CodeKind::DerivedConstructor => {
                // In the register after the parameters, where a return looks for it.
                let cell = self.temp();
                self.emit(Op::NewRefUninit, &[cell]);
                let id = self.hide(cell);
                self.f().this_cell = Some(id);
            }
            _ => {}
        }
        let symbol_of = |name: &BindingIdentifier| {
            name.symbol_id
                .get()
                .expect("the analysis numbers each binding")
        };
        // Every name the parameters bind, a pattern's in its order.
        let mut names = Vec::new();
        for item in &params.items {
            names.extend(
                item.pattern
                    .get_binding_identifiers()
                    .into_iter()
                    .map(symbol_of),
            );
        }
        let rest: Vec<SymbolId> = match &params.rest {
            Some(rest) => rest
                .rest
                .argument
                .get_binding_identifiers()
                .into_iter()
                .map(symbol_of)
                .collect(),
            None => Vec::new(),
        };
        let simple = params.rest.is_none()
            && params.items.iter().all(|item| {
                item.initializer.is_none()
                    && matches!(item.pattern, BindingPattern::BindingIdentifier(_))
            });
        // A `var arguments` of the function is a binding of its own, which starts as the
        // arguments object all the same.
        // With parameters that are not plain, the body's `var`s are a scope of their own.
        let body_scope = match simple {
            true => None,
            false => self.scoping().body_scope(scope),
        };
        let mut declared = self.scoping().get_bindings(body_scope.unwrap_or(scope));
        let declared = declared.find(|(name, _)| *name == "arguments");
        let var_arguments = declared.map(|(_, symbol)| symbol).filter(|symbol| {
            let flags = self.scoping().symbol_flags(*symbol);
            let var = flags.contains(SymbolFlags::FunctionScopedVariable);
            var && !flags.contains(SymbolFlags::Function) && !names.contains(symbol)
        });
        let named = var_arguments.is_some() || self.names_arguments.contains(&scope);
        let own_arguments = !kind.is_arrow() && named;
        let mapped = own_arguments && !strict && simple;

        // Where each parameter lives. With plain parameters that is the register its
        // argument arrives in, or a variable reference made from it.
        let first_cell = self.f().b.top;
        for (register, symbol) in (0..).zip(&names) {
            let index = symbol.index();
            if simple && (mapped || self.captured[index]) {
                let cell = self.temp();
                self.emit(Op::NewRef, &[cell]);
                self.emit(Op::StoreRef, &[cell, register]);
                self.locs[index] = Some(Loc::Cell(cell));
            } else if simple {
                self.locs[index] = Some(Loc::Reg(register));
            }
            self.initialized[index] = simple;
        }
        if !simple {
            // Each parameter is a binding that is not initialised until the ones before it
            // are: a default value may not read it.
            names
                .iter()
                .chain(&rest)
                .for_each(|symbol| self.late_params[symbol.index()] = true);
            self.declare(names.iter().chain(&rest).copied());
        }
        if let Some(id) = definition.id {
            self.callee_name(id);
        }
        let mark = self.enter_scope(scope);
        let var_object = self.var_objects.contains(&scope);
        if var_object {
            // What the evals the function calls declare; with parameters that are not
            // plain, what those of the parameters declare.
            self.var_scope(scope);
        }

        if own_arguments {
            let (object, cell) = (self.temp(), self.temp());
            match mapped {
                true => self.emit(Op::CreateMappedArguments, &[object, first_cell]),
                false => self.emit(Op::CreateArguments, &[object]),
            }
            self.emit(Op::NewRef, &[cell]);
            self.emit(Op::StoreRef, &[cell, object]);
            self.f().arguments = Some(cell);
            if let Some(symbol) = var_arguments.filter(|_| simple) {
                let binding = self.symbol(symbol);
                self.initialize(symbol, binding, object);
            }
        }
        if !simple {
            self.f().in_params = true;
            for (register, item) in (0..).zip(&params.items) {
                if let Some(initializer) = &item.initializer {
                    let given = self.label();
                    self.jump(Op::JumpIfNotUndefined, Some(register), given);
                    let name = item.pattern.get_identifier_name();
                    let name = name.map(utf16).unwrap_or_default();
                    self.named(initializer, &name, register)?;
                    self.bind(given);
                }
                self.bind_pattern(&item.pattern, register)?;
            }
            if let Some(rest) = &params.rest {
                let array = self.temp();
                self.emit(Op::CreateRest, &[array, count]);
                self.bind_pattern(&rest.rest.argument, array)?;
            }
            self.f().in_params = false;
            // The body's variables are in a scope of their own, inside the parameters':
            // a `var` named as a parameter starts with its value, and the evals of the
            // body declare in an object of their own.
            if let Some(body) = body_scope {
                self.enter_body(scope, body);
            }
            // A `var arguments` starts with what the parameters left of the arguments object.
            if let (Some(symbol), Some(cell)) = (var_arguments, self.f().arguments) {
                let value = self.temp();
                self.emit(Op::LoadRef, &[value, cell]);
                let binding = self.symbol(symbol);
                self.initialize(symbol, binding, value);
            }
            if var_object {
                self.var_scope(scope);
            }
        }

        match &definition.body {
            Body::Statements(body) => {
                if kind.is_generator() {
                    // The generator is made once the parameters are bound.
                    self.emit(Op::InitialYield, &[]);
                }
                self.statements(&body.statements)?;
                let result = self.temp();
                self.emit(Op::LoadUndefined, &[result]);
                self.emit(Op::Return, &[result]);
            }
            Body::Expression(expression) => {
                self.position(expression.span());
                self.return_value(expression)?;
            }
        }
        self.dynamic.retain(|(object, _)| *object != scope);
        if let Some(body) = body_scope {
            self.exit_scope(body, mark);
        }
        self.exit_scope(scope, mark);

        let Func { b, captures, .. } = self.funcs.pop().expect("the function");
        let assembled = b.assemble(span.start);
        let name = JsString::from_utf16(&mut self.rt.heap, definition.name);
        let is_plain = |item: &FormalParameter| item.initializer.is_none();
        let code = self.code(Code {
            bytes: assembled.bytes,
            constants: assembled.constants,
            registers: assembled.registers,
            params: count,
            length: params
                .items
                .iter()
                .take_while(|item| is_plain(item))
                .count() as u32,
            all_args: own_arguments || params.rest.is_some(),
            handlers: assembled.handlers,
            positions: assembled.positions,
            feedback: assembled.feedback,
            callees: assembled.callees,
            strict,
            kind,
            name,
            source: self.source.clone(),
            span: (span.start, span.end),
            globals: Globals::default(),
            ic: Default::default(),
            insns: Default::default(),
            starts: Default::default(),
        })?;
        let captures = captures.into_iter().map(|(outer, _)| outer).collect();
        Ok((code, captures))
    }

    /// Gives each of `symbols` a register, or a variable reference when a closure captures
    /// it, marked as not initialised.
    /// A new object for the variables the sloppy direct evals of the code of `scope` that
    /// follows declare, found before the ones made before it.
    fn var_scope(&mut self, scope: ScopeId) {
        let object = self.temp();
        self.emit(Op::NewVarScope, &[object]);
        let id = self.hide(object);
        self.dynamic.push((scope, id));
    }

    /// Enters the scope `body` of the body of the function whose parameters' scope is
    /// `scope`: each `var` of it named as a parameter starts with the parameter's value, and
    /// each other one in a register undefined, whatever the parameters left there.
    fn enter_body(&mut self, scope: ScopeId, body: ScopeId) {
        self.enter_scope(body);
        let analysis = self.scoping();
        for (name, symbol) in analysis.get_bindings(body) {
            let flags = analysis.symbol_flags(symbol);
            if !flags.contains(SymbolFlags::StartsWithParameter) {
                if let Some(Loc::Reg(register)) = self.locs[symbol.index()]
                    && !self.is_lexical(symbol)
                {
                    self.emit(Op::LoadUndefined, &[register]);
                }
                continue;
            }
            let parameter = analysis
                .get_binding(scope, name)
                .expect("a var that starts with a parameter's value names one");
            let mark = self.f().b.top;
            let value = self.temp();
            let resolved = self.symbol(parameter);
            self.read_here(resolved, value);
            let (symbol, binding) = self.binding_of(symbol);
            self.initialize(symbol, binding, value);
            self.f().b.top = mark;
        }
    }

    pub(super) fn declare(&mut self, symbols: impl Iterator<Item = SymbolId>) {
        for symbol in symbols {
            let register = self.temp();
            let loc = if self.captured[symbol.index()] {
                self.emit(Op::NewRefUninit, &[register]);
                Loc::Cell(register)
            } else {
                self.uninit[symbol.index()] = Some(self.f().b.len());
                self.emit(Op::LoadUninit, &[register]);
                Loc::Reg(register)
            };
            self.locs[symbol.index()] = Some(loc);
        }
    }

    /// Binds the name of a function expression to the function, inside it. A parameter or
    /// a `var` of the same name is that binding instead.
    fn callee_name(&mut self, id: &BindingIdentifier<'a>) {
        let symbol = id
            .symbol_id
            .get()
            .expect("the analysis numbers each binding");
        let flags = self.scoping().symbol_flags(symbol);
        let shadowed = flags.contains(SymbolFlags::FunctionScopedVariable);
        if shadowed || self.locs[symbol.index()].is_some() {
            return;
        }
        let function = self.temp();
        self.emit(Op::LoadCallee, &[function]);
        self.locs[symbol.index()] = Some(if self.captured[symbol.index()] {
            let cell = self.temp();
            self.emit(Op::NewRef, &[cell]);
            self.emit(Op::StoreRef, &[cell, function]);
            Loc::Cell(cell)
        } else {
            Loc::Reg(function)
        });
        self.initialized[symbol.index()] = true;
        self.callee_names[symbol.index()] = true;
    }

    /// The function object of a function expression or declaration, in `dst`; `name` is
    /// the one it gets from where it is defined when it has none of its own.
    pub(super) fn function_object(
        &mut self,
        function: &Function<'a>,
        kind: CodeKind,
        name: &[u16],
        span: Span,
        dst: Reg,
    ) -> Compiled {
        let kind = match (function.r#async, function.generator) {
            (true, true) => CodeKind::AsyncGenerator,
            (true, false) => CodeKind::Async,
            (false, true) => CodeKind::Generator,
            (false, false) => kind,
        };
        let body = function.body.as_ref().expect("a function has a body");
        let id = function.id.as_ref();
        let own = id.map(|id| utf16(id.name));
        let definition = Definition {
            kind,
            scope: function
                .scope_id
                .get()
                .expect("the analysis numbers each scope"),
            params: &function.params,
            body: Body::Statements(body),
            span,
            name: own.as_deref().unwrap_or(name),
            id: id.filter(|_| function.is_expression()),
        };
        self.closure(definition, dst)
    }

    pub(super) fn arrow(
        &mut self,
        arrow: &ArrowFunctionExpression<'a>,
        name: &[u16],
        dst: Reg,
    ) -> Compiled {
        let body = match &arrow.body {
            ArrowFunctionBody::FunctionBody(body) => Body::Statements(body),
            expression => Body::Expression(expression.to_expression()),
        };
        let definition = Definition {
            kind: match arrow.r#async {
                true => CodeKind::AsyncArrow,
                false => CodeKind::Arrow,
            },
            scope: arrow
                .scope_id
                .get()
                .expect("the analysis numbers each scope"),
            params: &arrow.params,
            body,
            span: arrow.span,
            name,
            id: None,
        };
        self.closure(definition, dst)
    }

    /// Compiles `e` into `dst`; a function or an arrow without a name of its own is called
    /// `name`.
    pub(super) fn named(&mut self, e: &Expression<'a>, name: &[u16], dst: Reg) -> Compiled {
        match e.without_parentheses() {
            Expression::FunctionExpression(function) if function.id.is_none() => {
                self.function_object(function, CodeKind::Function, name, function.span, dst)
            }
            Expression::ArrowFunctionExpression(arrow) => self.arrow(arrow, name, dst),
            Expression::ClassExpression(class) if class.id.is_none() => {
                self.class(class, super::class::ClassName::Units(name), dst)
            }
            _ => self.expr(e, dst),
        }
    }

    /// Binds the function declarations among `body` before any of its statements runs.
    pub(super) fn hoist(&mut self, body: &[Statement<'a>], global: bool) -> Compiled {
        for statement in body {
            let Some(function) = super::declared_function(statement) else {
                continue;
            };
            let (symbol, binding) = self.declared(function);
            let mark = self.f().b.top;
            let object = match binding.var {
                Var::Reg(register) => register,
                _ => self.temp(),
            };
            self.function_object(function, CodeKind::Function, &[], function.span, object)?;
            match (global, binding.var) {
                (true, Var::Global(name)) => self.emit(Op::DefineGlobalFunction, &[name, object]),
                _ => self.initialize(symbol, binding, object),
            }
            self.f().b.top = mark;
        }
        Ok(())
    }

    // Returning.

    /// Whether a call in return position may take the place of the running frame: in
    /// strict code, where no `try` waits for it and no iterator is to be closed.
    fn tail_calls(&mut self) -> bool {
        let f = self.f();
        f.strict
            && !matches!(f.kind, CodeKind::Script | CodeKind::Eval)
            && !f.kind.suspends()
            && f.this_cell.is_none()
            && f.control
                .iter()
                .all(|c| matches!(c, Control::Target { iterator: None, .. }))
    }

    /// Returns the value of `e` from the function.
    pub(super) fn return_value(&mut self, e: &Expression<'a>) -> Compiled {
        if !self.tail_calls() {
            let value = self.value(e)?;
            if self.f().kind == CodeKind::AsyncGenerator {
                // An async generator awaits what it returns.
                self.emit_await(value, value);
            }
            self.leave_function(value);
            return Ok(());
        }
        let mark = self.f().b.top;
        let compiled = self.tail(e);
        self.f().b.top = mark;
        compiled
    }

    /// `return e` where a call in tail position is a tail call.
    fn tail(&mut self, e: &Expression<'a>) -> Compiled {
        match e.without_parentheses() {
            Expression::CallExpression(call)
                if !call.optional
                    && !call.callee.is_super()
                    && !call.arguments.iter().any(Argument::is_spread) =>
            {
                if let Some(&site) = self.eval_calls.get(&call.span.start) {
                    return self.tail_eval(call, site);
                }
                let (callee, this, first) = self.call_parts(call)?;
                self.position(call.span);
                let count = call.arguments.len() as u32;
                self.emit(Op::TailCall, &[callee, this, first, count]);
                self.name_callee(&call.callee);
            }
            Expression::TaggedTemplateExpression(tagged) => {
                let (callee, this, first, count) = self.tagged_parts(tagged)?;
                self.emit(Op::TailCall, &[callee, this, first, count]);
                self.name_callee(&tagged.tag);
            }
            Expression::ConditionalExpression(conditional) => {
                let otherwise = self.label();
                let test = self.operand(&conditional.test, true)?;
                self.jump(Op::JumpIfFalse, Some(test), otherwise);
                self.return_value(&conditional.consequent)?;
                self.bind(otherwise);
                self.return_value(&conditional.alternate)?;
            }
            Expression::LogicalExpression(logical) => {
                let left = self.value(&logical.left)?;
                let end = self.label();
                self.short_circuit(logical.operator, left, end);
                self.return_value(&logical.right)?;
                self.bind(end);
                self.emit(Op::Return, &[left]);
            }
            Expression::SequenceExpression(sequence) => {
                let (last, before) = sequence.expressions.split_last().expect("not empty");
                for expression in before {
                    self.value(expression)?;
                }
                self.return_value(last)?;
            }
            _ => {
                let value = self.value(e)?;
                self.emit(Op::Return, &[value]);
            }
        }
        Ok(())
    }

    /// Returns `value`, after the `finally` blocks the `return` is inside of and the closing
    /// of the iterators it leaves.
    pub(super) fn leave_function(&mut self, value: Reg) {
        let exits = self.exits(0, true);
        if exits.is_empty() {
            return self.emit(Op::Return, &[value]);
        }
        // The blocks run with the function's registers: the value waits where they do not
        // reach.
        let f = self.f();
        while f.returned.len() <= f.finalizers {
            let register = f.b.late_register();
            f.returned.push(register);
        }
        let kept = f.returned[f.finalizers];
        self.emit(Op::Move, &[kept, value]);
        self.leave_through(&exits);
        self.emit(Op::Return, &[kept]);
    }

    /// What leaving the control stack's entries from `from` on runs, the innermost first:
    /// `finally` blocks, and the closing of iterators. The iterator of the entry at `from`
    /// itself is closed when `closing`.
    pub(super) fn exits(&mut self, from: usize, closing: bool) -> Vec<Exit> {
        let inside = self.f().control[from..].iter().enumerate().rev();
        let exits = inside.filter_map(|(index, control)| match control {
            Control::Finally { ret, block } => Some(Exit::Finally(*ret, *block)),
            Control::Iterator(record) => Some(Exit::Close(*record)),
            Control::Target {
                iterator: Some(record),
                ..
            } if index > 0 || closing => Some(Exit::Close(*record)),
            _ => None,
        });
        exits.collect()
    }

    /// Runs what `exits` lists, in its order.
    pub(super) fn leave_through(&mut self, exits: &[Exit]) {
        for exit in exits {
            match *exit {
                Exit::Finally(ret, block) => self.jump(Op::Gosub, Some(ret), block),
                Exit::Close(record) if self.f().async_records.contains(&record) => {
                    let mark = self.f().b.top;
                    self.async_close(record);
                    self.f().b.top = mark;
                }
                Exit::Close(record) => self.emit(Op::IteratorClose, &[record]),
            }
        }
    }

    // try.

    pub(super) fn block(&mut self, block: &BlockStatement<'a>) -> Compiled {
        let scope = block
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        let mark = self.enter_scope(scope);
        self.statements(&block.body)?;
        self.exit_scope(scope, mark);
        Ok(())
    }

    pub(super) fn try_statement(&mut self, statement: &TryStatement<'a>) -> Compiled {
        let exception = self.temp();
        let finalizer = statement.finalizer.as_ref();
        let finally = finalizer.map(|_| (self.temp(), self.label()));
        let (start, end, done) = (self.label(), self.label(), self.label());
        let leave = |compiler: &mut Self| {
            if let Some((ret, block)) = finally {
                compiler.jump(Op::Gosub, Some(ret), block);
            }
            compiler.jump(Op::Jump, None, done);
        };

        self.bind(start);
        if let Some((ret, block)) = finally {
            self.f().control.push(Control::Finally { ret, block });
        }
        if statement.handler.is_some() {
            self.f().control.push(Control::Protected);
        }
        self.block(&statement.block)?;
        if statement.handler.is_some() {
            self.f().control.pop();
        }
        self.bind(end);
        leave(self);

        let mut covered = end;
        if let Some(handler) = &statement.handler {
            let catch = self.label();
            self.bind(catch);
            self.f().b.handler(start, end, catch, exception);
            let catch_scope = handler
                .scope_id
                .get()
                .expect("the analysis numbers each scope");
            let catch_mark = self.enter_scope(catch_scope);
            let mut outside = None;
            match handler.param.as_ref().map(|param| &param.pattern) {
                Some(BindingPattern::BindingIdentifier(name)) => {
                    let (symbol, binding) = self.binding(name);
                    self.initialize(symbol, binding, exception);
                    // A `var` of the parameter's name in the block is a binding of the
                    // function, but what its declaration assigns is the parameter.
                    let var_scope = self.scoping().function_scope(catch_scope);
                    if let Some(var) = self.scoping().get_binding(var_scope, name.name)
                        && var != symbol
                        && self.scoping().symbol_flags(var).is_var()
                    {
                        outside = Some((var, self.catch_names.insert(var, symbol)));
                    }
                }
                Some(pattern) => {
                    let value = self.temp();
                    self.emit(Op::Move, &[value, exception]);
                    self.bind_pattern(pattern, value)?;
                }
                None => {}
            }
            let scope = handler
                .body
                .scope_id
                .get()
                .expect("the analysis numbers each scope");
            let mark = self.enter_scope(scope);
            let body = self.statements(&handler.body.body);
            if let Some((var, around)) = outside {
                match around {
                    Some(parameter) => self.catch_names.insert(var, parameter),
                    None => self.catch_names.remove(&var),
                };
            }
            body?;
            self.exit_scope(scope, mark);
            self.exit_scope(catch_scope, catch_mark);
            covered = self.label();
            self.bind(covered);
            leave(self);
        }
        if let (Some((ret, block)), Some(finalizer)) = (finally, &statement.finalizer) {
            self.f().control.pop();
            // What the try block or the catch block throws passes through the finally block.
            let thrown = self.label();
            self.bind(thrown);
            self.f().b.handler(start, covered, thrown, exception);
            self.jump(Op::Gosub, Some(ret), block);
            self.emit(Op::Rethrow, &[exception]);
            self.bind(block);
            self.f().finalizers += 1;
            // What the block's statements give is not the statement's value.
            let completion = self.f().completion;
            let kept = completion.map(|completion| {
                let kept = self.temp();
                self.emit(Op::Move, &[kept, completion]);
                // A `break` out of the block leaves the block's own value.
                self.emit(Op::LoadUndefined, &[completion]);
                kept
            });
            self.block(finalizer)?;
            if let (Some(completion), Some(kept)) = (completion, kept) {
                self.emit(Op::Move, &[completion, kept]);
            }
            self.f().finalizers -= 1;
            self.emit(Op::Ret, &[ret]);
        }
        self.bind(done);
        Ok(())
    }
}

/// What a jump out of statements runs on its way.
pub(super) enum Exit {
    /// A `finally` block: where it keeps where to come back to, and where it is.
    Finally(Reg, super::Label),
    /// The closing of an iterator record.
    Close(Reg),
}

impl Func<'_> {
    pub(super) fn new(scope: ScopeId, strict: bool, kind: CodeKind) -> Self {
        Func {
            b: Builder::default(),
            scope,
            strict,
            kind,
            control: Vec::new(),
            chains: Vec::new(),
            captures: Vec::new(),
            captured: std::collections::HashMap::new(),
            arguments: None,
            returned: Vec::new(),
            finalizers: 0,
            this_cell: None,
            callee: None,
            async_records: Vec::new(),
            completion: None,
            in_params: false,
            in_field: false,
            eval_nodes: std::collections::HashMap::new(),
            outer_node: None,
        }
    }
}
