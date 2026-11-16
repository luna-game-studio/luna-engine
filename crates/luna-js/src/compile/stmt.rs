//! Statements.

use oxc_ast::ast::*;
use oxc_span::GetSpan;
use oxc_syntax::symbol::SymbolId;

use super::{Compiled, Compiler, Control, Loc, Var, utf16};
use crate::bytecode::{Builder, Label, Op};

impl<'a> Compiler<'a, '_> {
    /// The statements of a block or a function: its function declarations first.
    pub(super) fn statements(&mut self, body: &[Statement<'a>]) -> Compiled {
        self.hoist(body, false)?;
        self.run(body)
    }

    /// The statements of `body` in order, its function declarations bound already.
    pub(super) fn run(&mut self, body: &[Statement<'a>]) -> Compiled {
        let rest = body
            .iter()
            .filter(|statement| !matches!(statement, Statement::FunctionDeclaration(_)));
        rest.into_iter()
            .try_for_each(|statement| self.stmt(statement))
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
            Statement::ExpressionStatement(statement) => {
                self.value(&statement.expression)?;
            }
            Statement::VariableDeclaration(declaration) => self.declaration(declaration)?,
            Statement::BlockStatement(block) => self.block(block)?,
            Statement::FunctionDeclaration(function) => {
                // Not in a list of statements, whose declarations are bound when it is
                // entered: the body of an `if` or of a label.
                return self
                    .unsupported("a function declared as a statement's body", function.span);
            }
            Statement::ReturnStatement(statement) => match &statement.argument {
                Some(argument) => self.return_value(argument)?,
                None => {
                    let value = self.temp();
                    self.emit(Op::LoadUndefined, &[value]);
                    self.leave_function(value);
                }
            },
            Statement::TryStatement(statement) => self.try_statement(statement)?,
            Statement::EmptyStatement(_) | Statement::DebuggerStatement(_) => {}
            Statement::IfStatement(first) => {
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
                let (top, done) = self.begin_loop();
                self.bind(top);
                let test = self.operand(&while_loop.test, true)?;
                self.jump(Op::JumpIfFalse, Some(test), done);
                self.stmt(&while_loop.body)?;
                self.jump(Op::Jump, None, top);
                self.end_loop(done);
            }
            Statement::DoWhileStatement(do_loop) => {
                let body = self.label();
                let (test, done) = self.begin_loop();
                self.bind(body);
                self.stmt(&do_loop.body)?;
                self.bind(test);
                let condition = self.operand(&do_loop.test, true)?;
                self.jump(Op::JumpIfTrue, Some(condition), body);
                self.end_loop(done);
            }
            Statement::ForStatement(for_loop) => self.for_loop(for_loop)?,
            Statement::ForInStatement(for_in) => self.for_in(for_in)?,
            Statement::BreakStatement(statement) => {
                let label = statement.label.as_ref().map(|label| label.name.as_str());
                self.leave_to(label, false);
            }
            Statement::ContinueStatement(statement) => {
                let label = statement.label.as_ref().map(|label| label.name.as_str());
                self.leave_to(label, true);
            }
            Statement::LabeledStatement(labeled) => {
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
                });
                self.stmt(&labeled.body)?;
                self.f().control.pop();
                self.bind(done);
            }
            Statement::SwitchStatement(switch) => self.switch(switch)?,
            Statement::ThrowStatement(throw) => {
                let value = self.value(&throw.argument)?;
                self.position(throw.span);
                self.emit(Op::Throw, &[value]);
            }
            other => return self.unsupported(statement_name(other), other.span()),
        }
        Ok(())
    }

    fn declaration(&mut self, declaration: &VariableDeclaration<'a>) -> Compiled {
        for declarator in &declaration.declarations {
            let BindingPattern::BindingIdentifier(identifier) = &declarator.id else {
                return self.unsupported("destructuring", declarator.span);
            };
            let (symbol, binding) = self.binding(identifier);
            let mark = self.f().b.top;
            match (&declarator.init, binding.var) {
                (Some(init), super::Var::Reg(register)) => {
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
        let (continue_to, break_to) = (self.label(), self.label());
        let labels = std::mem::take(&mut self.labels);
        self.f().control.push(Control::Target {
            labels,
            break_to,
            continue_to: Some(continue_to),
            breakable: true,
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
        for (ret, block) in self.finally_blocks(index) {
            self.jump(Op::Gosub, Some(ret), block);
        }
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
        // The object is evaluated while a `let` or `const` of the head is not initialised.
        let (walk, key) = (self.temp(), self.temp());
        self.expr(&for_in.right, key)?;
        self.emit(Op::ForInStart, &[walk, key]);
        let (next, done) = self.begin_loop();
        self.bind(next);
        self.position(for_in.span);
        self.emit(Op::ForInNext, &[key, walk, Builder::to(done)]);
        let scratch = self.f().b.top;
        match &for_in.left {
            ForStatementLeft::VariableDeclaration(declaration) => {
                let [declarator] = declaration.declarations.as_slice() else {
                    unreachable!("the parser takes one binding in the head of a for-in loop");
                };
                if declarator.init.is_some() {
                    return self.unsupported("an initializer in a for-in head", declarator.span);
                }
                let BindingPattern::BindingIdentifier(identifier) = &declarator.id else {
                    return self.unsupported("destructuring", declarator.span);
                };
                let (symbol, binding) = self.binding(identifier);
                if let (Var::Cell(cell), true) = (binding.var, self.is_lexical(symbol)) {
                    // Each iteration has its own binding for the closures it makes.
                    self.emit(Op::NewRefUninit, &[cell]);
                }
                self.initialize(symbol, binding, key);
            }
            ForStatementLeft::AssignmentTargetIdentifier(identifier) => {
                let binding = self.reference(identifier);
                self.write(binding, key);
            }
            left => match left.as_member_expression() {
                Some(target) => {
                    let place = self.target_place(target, false)?;
                    self.set(place, key);
                }
                None => return self.unsupported("destructuring", left.span()),
            },
        }
        self.f().b.top = scratch;
        self.stmt(&for_in.body)?;
        self.jump(Op::Jump, None, next);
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
        Statement::ForOfStatement(_) => "iteration over an object",
        Statement::WithStatement(_) => "with",
        Statement::ClassDeclaration(_) => "a class",
        _ => "a module's syntax",
    }
}
