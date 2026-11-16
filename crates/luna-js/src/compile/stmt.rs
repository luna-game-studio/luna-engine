//! Statements.

use oxc_ast::ast::*;
use oxc_span::GetSpan;
use oxc_syntax::symbol::SymbolId;

use super::{Compiled, Compiler, Control, Loc, Var, utf16};
use crate::bytecode::{Builder, CodeKind, Label, Op, Reg};

impl<'a> Compiler<'a, '_> {
    /// The statements of a block or a function: its function declarations first.
    pub(super) fn statements(&mut self, body: &[Statement<'a>]) -> Compiled {
        self.hoist(body, false)?;
        self.run(body)
    }

    /// The statements of `body` in order, its function declarations bound already: where
    /// one is, its twin takes its value.
    pub(super) fn run(&mut self, body: &[Statement<'a>]) -> Compiled {
        for statement in body {
            match super::declared_function(statement) {
                Some(function) => self.twin(function),
                None => self.stmt(statement)?,
            }
        }
        Ok(())
    }

    /// Evaluates the declaration of a function declared in a block of sloppy code: its
    /// `var` twin, if it has one, takes the value the block's binding has.
    fn twin(&mut self, function: &Function<'a>) {
        let scope = function
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        let Some(&symbol) = self.blocks.inner.get(&scope) else {
            return;
        };
        let Some(&twin) = self.blocks.twins.get(&symbol) else {
            return;
        };
        let mark = self.f().b.top;
        let value = self.temp();
        let inner = self.symbol(symbol);
        self.read(inner, value);
        let outer = self.symbol(twin);
        match outer.var {
            Var::Global(name) if self.blocks.made.contains(&twin) && outer.found.is_none() => {
                self.emit(Op::SetGlobalTwin, &[name, value]);
            }
            _ => self.write(outer, value),
        }
        self.f().b.top = mark;
    }

    /// A function declared as the clause of an `if` in sloppy code, as if in a block of its
    /// own: made when the clause runs, and given to its binding and its twin.
    fn clause_function(&mut self, function: &Function<'a>) -> Compiled {
        let own = function
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        let block = self
            .scoping()
            .scope_parent_id(own)
            .expect("a function is in a scope");
        let mark = self.enter_scope(block);
        let (symbol, binding) = self.declared(function);
        let object = self.temp();
        self.function_object(function, CodeKind::Function, &[], function.span, object)?;
        self.initialize(symbol, binding, object);
        self.twin(function);
        self.exit_scope(block, mark);
        Ok(())
    }

    pub(super) fn stmt(&mut self, statement: &Statement<'a>) -> Compiled {
        self.enter(statement.span())?;
        let mark = self.f().b.top;
        self.position(statement.span());
        let compiled = self.stmt_inner(statement);
        self.f().b.top = mark;
        self.leave();
        compiled
    }

    fn stmt_inner(&mut self, statement: &Statement<'a>) -> Compiled {
        match statement {
            Statement::ExpressionStatement(statement) => match self.f().completion {
                // The value of the script or eval that the statement is last in.
                Some(completion) => self.expr(&statement.expression, completion)?,
                None => _ = self.value(&statement.expression)?,
            },
            Statement::VariableDeclaration(declaration) => self.declaration(declaration)?,
            Statement::BlockStatement(block) => self.block(block)?,
            // Not in a list of statements, whose declarations are bound when it is entered:
            // the clause of an `if`.
            Statement::FunctionDeclaration(function) => self.clause_function(function)?,
            Statement::ReturnStatement(statement) => match &statement.argument {
                Some(argument) => self.return_value(argument)?,
                None => {
                    let value = self.temp();
                    self.emit(Op::LoadUndefined, &[value]);
                    self.leave_function(value);
                }
            },
            Statement::TryStatement(statement) => {
                self.reset_completion();
                self.try_statement(statement)?
            }
            Statement::WithStatement(with) => self.with(with)?,
            Statement::EmptyStatement(_) | Statement::DebuggerStatement(_) => {}
            Statement::IfStatement(first) => {
                self.reset_completion();
                // `else if` chains are as deep as they are long: a loop follows them.
                let end = self.label();
                let mut branch = &**first;
                loop {
                    let otherwise = self.label();
                    let mark = self.f().b.top;
                    let test = self.operand(&branch.test, true)?;
                    self.jump(Op::JumpIfFalse, Some(test), otherwise);
                    self.f().b.top = mark;
                    self.stmt(&branch.consequent)?;
                    let Some(alternate) = &branch.alternate else {
                        self.bind(otherwise);
                        break;
                    };
                    self.jump(Op::Jump, None, end);
                    self.bind(otherwise);
                    match alternate {
                        Statement::IfStatement(next) => branch = next,
                        other => {
                            self.stmt(other)?;
                            break;
                        }
                    }
                }
                self.bind(end);
            }
            Statement::WhileStatement(while_loop) => {
                self.reset_completion();
                let (top, done) = self.begin_loop();
                self.bind(top);
                let test = self.operand(&while_loop.test, true)?;
                self.jump(Op::JumpIfFalse, Some(test), done);
                self.stmt(&while_loop.body)?;
                self.jump(Op::Jump, None, top);
                self.end_loop(done);
            }
            Statement::DoWhileStatement(do_loop) => {
                self.reset_completion();
                let body = self.label();
                let (test, done) = self.begin_loop();
                self.bind(body);
                self.stmt(&do_loop.body)?;
                self.bind(test);
                let condition = self.operand(&do_loop.test, true)?;
                self.jump(Op::JumpIfTrue, Some(condition), body);
                self.end_loop(done);
            }
            Statement::ForStatement(for_loop) => {
                self.reset_completion();
                self.for_loop(for_loop)?
            }
            Statement::ForInStatement(for_in) => {
                self.reset_completion();
                self.for_in(for_in)?
            }
            Statement::ForOfStatement(for_of) => {
                self.reset_completion();
                self.for_of(for_of)?
            }
            Statement::BreakStatement(statement) => {
                let label = statement.label.as_ref().map(|label| label.name.as_str());
                self.leave_to(label, false);
            }
            Statement::ContinueStatement(statement) => {
                let label = statement.label.as_ref().map(|label| label.name.as_str());
                self.leave_to(label, true);
            }
            Statement::LabeledStatement(labeled) => {
                if let Some(function) = super::declared_function(statement) {
                    // Bound with the declarations of its list of statements.
                    self.twin(function);
                    return Ok(());
                }
                self.labels.push(labeled.label.name.as_str());
                let is_loop = matches!(
                    labeled.body,
                    Statement::ForStatement(_)
                        | Statement::ForInStatement(_)
                        | Statement::ForOfStatement(_)
                        | Statement::WhileStatement(_)
                        | Statement::DoWhileStatement(_)
                        | Statement::LabeledStatement(_)
                );
                if is_loop {
                    // The loop takes the labels: `continue` may name them.
                    return self.stmt(&labeled.body);
                }
                let done = self.label();
                let labels = std::mem::take(&mut self.labels);
                self.f().control.push(Control::Target {
                    labels,
                    break_to: done,
                    continue_to: None,
                    breakable: false,
                    iterator: None,
                });
                self.stmt(&labeled.body)?;
                self.f().control.pop();
                self.bind(done);
            }
            Statement::SwitchStatement(switch) => {
                self.reset_completion();
                self.switch(switch)?
            }
            Statement::ClassDeclaration(class) => {
                let constructor = self.temp();
                self.class(class, super::class::ClassName::Units(&[]), constructor)?;
            }
            Statement::ImportDeclaration(_)
            | Statement::ExportAllDeclaration(_)
            | Statement::ExportDefaultDeclaration(_)
            | Statement::ExportDeclaration(_)
            | Statement::ExportNamedDeclaration(_)
            | Statement::ExportFromDeclaration(_) => self.module_statement(statement)?,
            Statement::ThrowStatement(throw) => {
                let value = self.value(&throw.argument)?;
                self.position(throw.span);
                self.emit(Op::Throw, &[value]);
            }
            other => return self.unsupported(statement_name(other), other.span()),
        }
        Ok(())
    }

    pub(super) fn declaration(&mut self, declaration: &VariableDeclaration<'a>) -> Compiled {
        for declarator in &declaration.declarations {
            let BindingPattern::BindingIdentifier(identifier) = &declarator.id else {
                let mark = self.f().b.top;
                let value = self.temp();
                match &declarator.init {
                    Some(init) => self.expr(init, value)?,
                    // `for (let [a] of …)` has none: its head binds each value.
                    None => self.emit(Op::LoadUndefined, &[value]),
                }
                self.bind_pattern(&declarator.id, value)?;
                self.f().b.top = mark;
                continue;
            };
            let (symbol, binding) = self.binding(identifier);
            let mark = self.f().b.top;
            match (&declarator.init, binding.var) {
                (Some(init), super::Var::Reg(register)) if binding.found.is_none() => {
                    self.expr_into_binding(init, identifier.name.as_str(), register)?;
                    self.initialize(symbol, binding, register);
                }
                (Some(init), _) => {
                    let value = self.temp();
                    self.named(init, &utf16(identifier.name.as_str()), value)?;
                    self.initialize(symbol, binding, value);
                }
                // `var x;` assigns nothing; `let x;` makes it undefined.
                (None, _) if declaration.kind.is_var() => {}
                (None, _) => {
                    let value = self.temp();
                    self.emit(Op::LoadUndefined, &[value]);
                    self.initialize(symbol, binding, value);
                }
            }
            self.f().b.top = mark;
        }
        Ok(())
    }

    /// A loop's labels for `continue` and `break`, with the loop on the control stack until
    /// [`Compiler::end_loop`].
    fn begin_loop(&mut self) -> (Label, Label) {
        self.begin_iteration(None)
    }

    /// [`Compiler::begin_loop`] for a loop that closes the iterator record `iterator` when
    /// something leaves it.
    fn begin_iteration(&mut self, iterator: Option<Reg>) -> (Label, Label) {
        let (continue_to, break_to) = (self.label(), self.label());
        let labels = std::mem::take(&mut self.labels);
        self.f().control.push(Control::Target {
            labels,
            break_to,
            continue_to: Some(continue_to),
            breakable: true,
            iterator,
        });
        (continue_to, break_to)
    }

    fn end_loop(&mut self, done: Label) {
        self.f().control.pop();
        self.bind(done);
    }

    /// Leaves for where `break` or `continue` goes: the innermost loop or `switch`, or the
    /// statement labelled `label`, after the `finally` blocks on the way.
    fn leave_to(&mut self, label: Option<&str>, continues: bool) {
        let found = self
            .f()
            .control
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, control)| {
                let Control::Target {
                    labels,
                    break_to,
                    continue_to,
                    breakable,
                    ..
                } = control
                else {
                    return None;
                };
                let named = match label {
                    Some(label) => labels.contains(&label),
                    None => *breakable && (!continues || continue_to.is_some()),
                };
                named.then(|| match continues {
                    true => (index, continue_to.expect("continue names a loop")),
                    false => (index, *break_to),
                })
            });
        let (index, to) = found.expect("the parser refuses a break or continue with no target");
        // A `break` closes the loop's own iterator; a `continue` goes on with it.
        let exits = self.exits(index, !continues);
        self.leave_through(&exits);
        self.jump(Op::Jump, None, to);
    }

    fn for_loop(&mut self, for_loop: &ForStatement<'a>) -> Compiled {
        let scope = for_loop
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        let mark = self.enter_scope(scope);
        // Each iteration has its own copy of the bindings a closure captures.
        let mut symbols: Vec<SymbolId> = self
            .scoping()
            .get_bindings(scope)
            .values()
            .copied()
            .collect();
        symbols.sort_unstable();
        let per_iteration: Vec<u32> = symbols
            .iter()
            .filter_map(|symbol| match self.locs[symbol.index()] {
                Some(Loc::Cell(cell)) => Some(cell),
                _ => None,
            })
            .collect();
        let copy = |compiler: &mut Self| {
            for cell in &per_iteration {
                compiler.emit(Op::CopyRef, &[*cell, *cell]);
            }
        };
        match &for_loop.init {
            Some(ForStatementInit::VariableDeclaration(declaration)) => {
                self.declaration(declaration)?
            }
            Some(init) => {
                self.value(init.to_expression())?;
            }
            None => {}
        }
        copy(self);
        let top = self.label();
        let (next, done) = self.begin_loop();
        self.bind(top);
        if let Some(test) = &for_loop.test {
            let test_mark = self.f().b.top;
            let condition = self.operand(test, true)?;
            self.jump(Op::JumpIfFalse, Some(condition), done);
            self.f().b.top = test_mark;
        }
        self.stmt(&for_loop.body)?;
        self.bind(next);
        copy(self);
        if let Some(update) = &for_loop.update {
            self.value(update)?;
        }
        self.jump(Op::Jump, None, top);
        self.end_loop(done);
        self.exit_scope(scope, mark);
        Ok(())
    }

    fn for_in(&mut self, for_in: &ForInStatement<'a>) -> Compiled {
        let scope = for_in
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        let mark = self.enter_scope(scope);
        // In sloppy code a `var` of the head may have an initialiser, evaluated first.
        if let ForStatementLeft::VariableDeclaration(declaration) = &for_in.left
            && declaration
                .declarations
                .iter()
                .any(|declarator| declarator.init.is_some())
        {
            let mark = self.f().b.top;
            self.declaration(declaration)?;
            self.f().b.top = mark;
        }
        // The object is evaluated while a `let` or `const` of the head is not initialised.
        let (walk, key) = (self.temp(), self.temp());
        self.expr(&for_in.right, key)?;
        self.emit(Op::ForInStart, &[walk, key]);
        let (next, done) = self.begin_loop();
        self.bind(next);
        self.position(for_in.span);
        self.emit(Op::ForInNext, &[key, walk, Builder::to(done)]);
        let scratch = self.f().b.top;
        self.loop_head(&for_in.left, scope, key)?;
        self.f().b.top = scratch;
        self.stmt(&for_in.body)?;
        self.jump(Op::Jump, None, next);
        self.end_loop(done);
        self.exit_scope(scope, mark);
        Ok(())
    }

    /// Gives the head of a `for…in` or `for…of` loop the value in `value`: a new binding of
    /// each name a `let` or `const` declares, for the closures of the iteration.
    fn loop_head(
        &mut self,
        left: &ForStatementLeft<'a>,
        scope: oxc_semantic::ScopeId,
        value: Reg,
    ) -> Compiled {
        match left {
            ForStatementLeft::VariableDeclaration(declaration) => {
                let [declarator] = declaration.declarations.as_slice() else {
                    unreachable!("the parser takes one binding in the head of a loop");
                };
                let mut symbols: Vec<SymbolId> = self
                    .scoping()
                    .get_bindings(scope)
                    .values()
                    .copied()
                    .collect();
                symbols.sort_unstable();
                for symbol in symbols {
                    if let (Some(Loc::Cell(cell)), true) =
                        (self.locs[symbol.index()], self.is_lexical(symbol))
                    {
                        self.emit(Op::NewRefUninit, &[cell]);
                    }
                }
                match &declarator.id {
                    BindingPattern::BindingIdentifier(identifier) => {
                        let (symbol, binding) = self.binding(identifier);
                        self.initialize(symbol, binding, value);
                    }
                    pattern => self.bind_pattern(pattern, value)?,
                }
            }
            left => self.assign_pattern(left.to_assignment_target(), value)?,
        }
        Ok(())
    }

    fn for_of(&mut self, for_of: &ForOfStatement<'a>) -> Compiled {
        let scope = for_of
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        let mark = self.enter_scope(scope);
        // The iterable is evaluated while a `let` or `const` of the head is not initialised.
        let iterable = self.value(&for_of.right)?;
        let record = self.temp();
        let (_, _, exception, value) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.position(for_of.right.span());
        let asynchronous = for_of.r#await;
        let get = if asynchronous {
            Op::GetAsyncIterator
        } else {
            Op::GetIterator
        };
        self.emit(get, &[record, iterable]);
        let (next, done) = self.begin_iteration(Some(record));
        self.bind(next);
        self.position(for_of.span);
        if asynchronous {
            self.f().async_records.push(record);
            let mark = self.f().b.top;
            let result = self.temp();
            self.emit(Op::IteratorCall, &[result, record]);
            self.emit_await(result, result);
            self.emit(
                Op::IteratorValue,
                &[value, result, record, Builder::to(done)],
            );
            self.f().b.top = mark;
        } else {
            self.emit(Op::IteratorNext, &[value, record, Builder::to(done)]);
        }
        let (start, end) = (self.label(), self.label());
        self.bind(start);
        let scratch = self.f().b.top;
        self.loop_head(&for_of.left, scope, value)?;
        self.f().b.top = scratch;
        self.stmt(&for_of.body)?;
        self.bind(end);
        self.jump(Op::Jump, None, next);
        // What the head or the body throws closes the iterator on its way out.
        let thrown = self.label();
        self.bind(thrown);
        self.f().b.handler(start, end, thrown, exception);
        if asynchronous {
            // AsyncIteratorClose after a throw: what `return` throws or gives is ignored,
            // its promise awaited all the same.
            let (closing, closed, skip) = (self.label(), self.label(), self.label());
            let (result, ignored) = (self.temp(), self.temp());
            self.bind(closing);
            self.emit(Op::AsyncCloseCall, &[result, record, Builder::to(skip)]);
            self.emit_await(result, result);
            self.bind(closed);
            self.f().b.handler(closing, closed, skip, ignored);
            self.bind(skip);
            self.f().async_records.pop();
        } else {
            self.emit(Op::IteratorCloseQuietly, &[record]);
        }
        self.emit(Op::Rethrow, &[exception]);
        self.end_loop(done);
        self.exit_scope(scope, mark);
        Ok(())
    }

    fn switch(&mut self, switch: &SwitchStatement<'a>) -> Compiled {
        let discriminant = self.value(&switch.discriminant)?;
        let scope = switch
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        self.switches.push(scope);
        let mark = self.enter_scope(scope);
        for case in &switch.cases {
            self.hoist(&case.consequent, false)?;
        }
        let done = self.label();
        let bodies: Vec<Label> = switch.cases.iter().map(|_| self.label()).collect();
        let matched = self.temp();
        let mut default = done;
        for (case, body) in switch.cases.iter().zip(&bodies) {
            match &case.test {
                Some(test) => {
                    let value = self.operand(test, true)?;
                    self.emit(Op::StrictEq, &[matched, discriminant, value]);
                    self.jump(Op::JumpIfTrue, Some(matched), *body);
                    self.f().b.top = matched + 1;
                }
                None => default = *body,
            }
        }
        self.jump(Op::Jump, None, default);
        let labels = std::mem::take(&mut self.labels);
        self.f().control.push(Control::Target {
            labels,
            break_to: done,
            continue_to: None,
            breakable: true,
            iterator: None,
        });
        for (case, body) in switch.cases.iter().zip(&bodies) {
            self.bind(*body);
            self.run(&case.consequent)?;
        }
        self.f().control.pop();
        self.bind(done);
        self.exit_scope(scope, mark);
        Ok(())
    }
}

/// What a statement the compiler does not take yet is called.
fn statement_name(statement: &Statement) -> &'static str {
    match statement {
        Statement::WithStatement(_) => "with",
        _ => "a module's syntax",
    }
}
