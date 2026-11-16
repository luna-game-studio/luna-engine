//! `eval` and functions made from text: the scope a direct eval's call describes for the
//! code it compiles, that code, the `with` statement, and the code of a function the
//! constructors of functions make.

use std::collections::HashSet;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_semantic::{ScopeFlags, ScopeId, SymbolFlags, SymbolId};

use super::func::{Body, Definition};
use super::{Compiled, Compiler, Entry, Func, Loc, Outer, Outside, utf16};
use crate::bytecode::{Code, CodeKind, Constant, EvalEntry, EvalScope, Globals, Op, Reg, Source};
use crate::front::{self, Goal, SyntaxError};
use crate::heap::Ref;
use crate::runtime::Runtime;
use crate::string::JsString;

/// What makes strict the code of an eval that strict code calls.
const STRICT: &str = "\"use strict\";";

/// Compiles `text`, the code of an eval called in the source `name`, in the scope `scope`
/// describes; `super_property` says whether its code may use `super.x`.
pub(crate) fn compile_eval(
    rt: &mut Runtime,
    name: &str,
    text: &str,
    scope: &EvalScope,
    super_property: bool,
) -> Result<Ref<Code>, (SyntaxError, Ref<Source>)> {
    let prefix = if scope.strict { STRICT } else { "" };
    let text = match text.strip_prefix("#!") {
        // A hashbang comment starts the text only: after the prefix it is a line's comment.
        Some(rest) if !prefix.is_empty() => format!("{prefix}//{rest}"),
        _ => format!("{prefix}{text}"),
    };
    let source = rt.heap.alloc(Source::new(name, &text));
    let allocator = Allocator::default();
    let compiled = (|| {
        let private: Vec<String> = scope
            .private
            .iter()
            .map(|(name, _)| rt.describe(name.atom()))
            .map(|name| name.trim_start_matches('#').to_string())
            .collect();
        let context = front::Context {
            new_target: scope.new_target,
            super_property,
            super_call: scope.super_call,
            private: private.clone(),
        };
        let program = front::parse_in(&allocator, &text, Goal::Script, &context)?;
        let mut semantic = front::analyze_in(&program, &context)?;
        let blocks = front::block_functions(semantic.scoping_mut(), &program);
        let mut compiler = Compiler::new(rt, &semantic, blocks, source.clone(), &program);
        let names: Vec<&str> = private
            .iter()
            .map(|name| &*allocator.alloc_str(name))
            .collect();
        compiler.eval(&program, scope, &names, prefix.len() as u32)
    })();
    compiled.map_err(|error| (error, source))
}

/// Compiles `text`, the source of a function the constructor of functions made: one
/// declaration of a function of `kind`, whose parameters are between `open` and `close`
/// and whose body starts at `body`, or a `SyntaxError`.
pub(crate) fn compile_function(
    rt: &mut Runtime,
    text: &str,
    kind: CodeKind,
    (open, close, body): (u32, u32, u32),
) -> Result<Ref<Code>, (SyntaxError, Ref<Source>)> {
    let source = rt.heap.alloc(Source::new("anonymous", text));
    let allocator = Allocator::default();
    let compiled = (|| {
        let program = front::parse(&allocator, text, Goal::Script)?;
        let mut semantic = front::analyze(&program)?;
        let blocks = front::block_functions(semantic.scoping_mut(), &program);
        let not_one = || {
            SyntaxError::new(
                "the text is not the parameters or the body of a function",
                0,
            )
        };
        let [Statement::FunctionDeclaration(function)] = program.body.as_slice() else {
            return Err(not_one());
        };
        let Some(own) = &function.body else {
            return Err(not_one());
        };
        // The parameters and the body are each what their text is, and no more.
        let parts = (
            function.params.span.start,
            function.params.span.end,
            own.span.start,
        );
        if parts != (open, close, body) || function.span.end as usize != text.len() {
            return Err(not_one());
        }
        let mut compiler = Compiler::new(rt, &semantic, blocks, source.clone(), &program);
        let root = program
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        compiler
            .funcs
            .push(Func::new(root, false, CodeKind::Script));
        // `anonymous` is no binding the function sees: the root's names are globals.
        compiler.enter_scope(root);
        let definition = Definition {
            kind,
            scope: function
                .scope_id
                .get()
                .expect("the analysis numbers each scope"),
            params: &function.params,
            body: Body::Statements(own),
            span: function.span,
            name: &utf16("anonymous"),
            id: None,
        };
        let (code, _) = compiler.function(&definition)?;
        Ok(code)
    })();
    compiled.map_err(|error| (error, source))
}

impl<'a> Compiler<'a, '_> {
    /// `with (object) body`.
    pub(super) fn with(&mut self, with: &WithStatement<'a>) -> Compiled {
        self.reset_completion();
        let object = self.value(&with.object)?;
        self.position(with.span);
        self.emit(Op::WithObject, &[object, object]);
        let id = self.hide(object);
        let scope = with
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        self.dynamic.push((scope, id));
        let mark = self.enter_scope(scope);
        let body = self.stmt(&with.body);
        self.exit_scope(scope, mark);
        self.dynamic.pop();
        body
    }

    /// Makes the value of the script or eval being compiled `undefined`, as a statement
    /// that may give none does when it starts.
    pub(super) fn reset_completion(&mut self) {
        if let Some(completion) = self.f().completion {
            self.emit(Op::LoadUndefined, &[completion]);
        }
    }

    /// `eval(…)`, a call that may be a direct eval, whose scope `site` is.
    pub(super) fn eval_call(
        &mut self,
        call: &CallExpression<'a>,
        site: ScopeId,
        dst: Reg,
    ) -> Compiled {
        if call.arguments.iter().any(Argument::is_spread) {
            let (callee, this) = self.callee_parts(call)?;
            let array = self.argument_array(&call.arguments)?;
            let scope = self.eval_scope(site);
            let constant = self.f().b.constant(Constant::Eval(Box::new(scope)));
            self.position(call.span);
            self.emit(Op::CallEvalArray, &[dst, callee, this, array, constant]);
            return Ok(());
        }
        let (callee, this, first) = self.call_parts(call)?;
        self.direct_eval(call, site, dst, [callee, this, first]);
        Ok(())
    }

    /// `return eval(…)` in strict code: a tail call unless what `eval` is is the realm's.
    pub(super) fn tail_eval(&mut self, call: &CallExpression<'a>, site: ScopeId) -> Compiled {
        let (callee, this, first) = self.call_parts(call)?;
        let other = self.label();
        self.jump(Op::JumpIfNotEval, Some(callee), other);
        let result = self.temp();
        self.direct_eval(call, site, result, [callee, this, first]);
        self.emit(Op::Return, &[result]);
        self.bind(other);
        let count = call.arguments.len() as u32;
        self.emit(Op::TailCall, &[callee, this, first, count]);
        self.name_callee(&call.callee);
        Ok(())
    }

    /// The call of `eval` whose function, `this` and first argument are in `parts`.
    fn direct_eval(&mut self, call: &CallExpression<'a>, site: ScopeId, dst: Reg, parts: [Reg; 3]) {
        let [callee, this, first] = parts;
        let scope = self.eval_scope(site);
        let constant = self.f().b.constant(Constant::Eval(Box::new(scope)));
        self.position(call.span);
        let count = call.arguments.len() as u32;
        self.emit(Op::CallEval, &[dst, callee, this, first, count, constant]);
    }

    /// What the code of a direct eval called in `site` reaches: every binding visible
    /// there, the innermost first, in registers the call copies them to.
    fn eval_scope(&mut self, site: ScopeId) -> EvalScope {
        let scoping = self.scoping();
        let root = scoping.root_scope_id();
        let var_scope = front::function_scope(scoping, site);
        let (mut entries, mut sources) = (Vec::new(), Vec::<Reg>::new());
        let slot = |sources: &mut Vec<Reg>, register: Reg| match sources
            .iter()
            .position(|source| *source == register)
        {
            Some(slot) => slot as u32,
            None => {
                sources.push(register);
                sources.len() as u32 - 1
            }
        };
        let mut seen = HashSet::new();
        let mut var_region = None;
        let scopes: Vec<ScopeId> = scoping.scope_ancestors(site).collect();
        for scope in scopes {
            let mut symbols: Vec<SymbolId> =
                scoping.get_bindings(scope).values().copied().collect();
            symbols.sort_unstable();
            // The body's lexical declarations are not yet in scope in the parameters.
            let in_params = self.f().in_params && scope == self.f().scope;
            for symbol in symbols {
                if !matches!(self.locs[symbol.index()], Some(Loc::Cell(_))) {
                    continue;
                }
                let flags = scoping.symbol_flags(symbol);
                if in_params
                    && flags.intersects(SymbolFlags::BlockScopedVariable | SymbolFlags::Class)
                {
                    continue;
                }
                let name = self.rt.name(scoping.symbol_name(symbol));
                if !seen.insert(name.atom()) {
                    continue;
                }
                let register = self.cell_of(Outer::Symbol(symbol));
                let callee_name = self.callee_names[symbol.index()];
                let import = flags.contains(SymbolFlags::Import);
                entries.push(EvalEntry::Binding {
                    name,
                    slot: slot(&mut sources, register),
                    lexical: self.is_lexical(symbol) || import,
                    constant: flags.contains(SymbolFlags::ConstVariable)
                        || import
                        || self.class_names.contains(&symbol),
                    quiet: callee_name,
                });
            }
            let flags = scoping.scope_flags(scope);
            let function =
                flags.contains(ScopeFlags::Function) && !flags.contains(ScopeFlags::Arrow);
            if function && scope != root {
                let name = self.rt.name("arguments");
                let has = self
                    .funcs
                    .iter()
                    .any(|f| f.scope == scope && f.arguments.is_some());
                if has && seen.insert(name.atom()) {
                    let register = self.cell_of(Outer::Arguments(scope));
                    entries.push(EvalEntry::Binding {
                        name,
                        slot: slot(&mut sources, register),
                        lexical: false,
                        constant: false,
                        quiet: false,
                    });
                }
            }
            if scope == var_scope {
                var_region = Some(entries.len());
            }
            if let Some(&(_, id)) = self.dynamic.iter().find(|(object, _)| *object == scope) {
                let register = self.hidden(id);
                entries.push(EvalEntry::Object {
                    slot: slot(&mut sources, register),
                });
            }
        }
        let strict = self.f().strict;
        let own = self.dynamic.iter().find(|(object, _)| *object == var_scope);
        let own = own
            .filter(|_| !strict && var_scope != root)
            .map(|(_, id)| *id);
        let mut var_object = own.map(|id| {
            let register = self.hidden(id);
            slot(&mut sources, register)
        });
        let mut var_region = var_region.unwrap_or(entries.len());
        let this = self.this_function();
        // A module's body is a function, but not one that `new.target` or `super` are of.
        let top = self.funcs[this].scope == root && self.outside.is_none();
        let (mut new_target, mut super_call) = match self.funcs[this].kind {
            CodeKind::Script | CodeKind::Eval => (false, false),
            _ if top => (false, false),
            kind => (true, kind == CodeKind::DerivedConstructor),
        };
        if let Some(outside) = &self.outside {
            // The eval's code calls another: its caller's scope is around this one's.
            let outer = outside.entries.clone();
            let region = (var_scope == root).then_some(outside.var_region);
            (new_target, super_call) = (outside.new_target, outside.super_call);
            let outer_object = outside.var_object;
            for (index, entry) in outer.into_iter().enumerate() {
                if region == Some(index) {
                    var_region = entries.len();
                }
                match entry {
                    Entry::Binding {
                        name,
                        hidden,
                        lexical,
                        constant,
                        quiet,
                    } => {
                        if !seen.insert(name.atom()) {
                            continue;
                        }
                        let register = self.hidden(hidden);
                        entries.push(EvalEntry::Binding {
                            name,
                            slot: slot(&mut sources, register),
                            lexical,
                            constant,
                            quiet,
                        });
                    }
                    Entry::Object(hidden) => {
                        let register = self.hidden(hidden);
                        entries.push(EvalEntry::Object {
                            slot: slot(&mut sources, register),
                        });
                    }
                }
            }
            if region.is_some_and(|region| region >= entries.len()) {
                var_region = entries.len();
            }
            if var_scope == root && !strict {
                var_object = outer_object.map(|id| {
                    let register = self.hidden(id);
                    slot(&mut sources, register)
                });
            }
        }
        let this_cell = self.funcs[this].this_cell.map(|id| {
            let register = self.hidden(id);
            slot(&mut sources, register)
        });
        let callee = match self.funcs[this].kind {
            CodeKind::Script => None,
            _ if top => None,
            CodeKind::Eval if self.funcs[this].callee.is_none() => None,
            _ => {
                let register = self.super_function();
                Some(slot(&mut sources, register))
            }
        };
        let mut private = Vec::new();
        let mut named = HashSet::new();
        let classes: Vec<(&str, u32)> = self.classes.iter().rev().flatten().copied().collect();
        for (name, id) in classes {
            if named.insert(name) {
                let register = self.hidden(id);
                let name = self.rt.name(name);
                private.push((name, slot(&mut sources, register)));
            }
        }
        // The call reads what its scope needs from registers that follow each other.
        let regs: Vec<u32> = sources
            .iter()
            .map(|source| {
                let register = self.temp();
                self.emit(Op::Move, &[register, *source]);
                register
            })
            .collect();
        let f = self.f();
        let parameters = f.in_params && !f.kind.is_arrow() && f.arguments.is_some();
        let field = match &self.outside {
            Some(outside) => outside.field,
            None => self.funcs[this].in_field,
        };
        EvalScope {
            field,
            parameters,
            strict,
            regs,
            entries,
            var_region,
            var_object,
            this_cell,
            callee,
            new_target,
            super_call,
            private,
        }
    }

    /// The code of an eval, in the scope `scope` describes, with the private names
    /// `private` of the classes around; its source starts with `prefix` bytes the eval
    /// was not given.
    fn eval(
        &mut self,
        program: &Program<'a>,
        scope: &EvalScope,
        private: &[&'a str],
        prefix: u32,
    ) -> Compiled<Ref<Code>> {
        let root = program
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        let strict = self.scoping().scope_flags(root).is_strict_mode();
        self.funcs.push(Func::new(root, strict, CodeKind::Eval));
        // What the caller gives: a hidden value for each.
        let mut hidden = Vec::new();
        for slot in 0..scope.regs.len() as u32 {
            let f = self.f();
            let register = f.b.late_register();
            f.b.emit_first(Op::GetCapture, &[register, slot]);
            self.hidden.push((root, register));
            let id = self.hidden.len() as u32 - 1;
            self.f().captures.push((Outer::Hidden(id), register));
            hidden.push(id);
        }
        let entries = scope.entries.iter().map(|entry| match entry {
            EvalEntry::Binding {
                name,
                slot,
                lexical,
                constant,
                quiet,
            } => Entry::Binding {
                name: name.clone(),
                hidden: hidden[*slot as usize],
                lexical: *lexical,
                constant: *constant,
                quiet: *quiet,
            },
            EvalEntry::Object { slot } => Entry::Object(hidden[*slot as usize]),
        });
        self.outside = Some(Outside {
            entries: entries.collect(),
            var_region: scope.var_region,
            var_object: scope.var_object.map(|slot| hidden[slot as usize]),
            new_target: scope.new_target,
            super_call: scope.super_call,
            field: scope.field,
        });
        if scope.field && !self.functions_naming_arguments_at_top().is_empty() {
            let message = "an eval in a class field's value may not name 'arguments'";
            return Err(SyntaxError::new(message, 0));
        }
        self.funcs[0].this_cell = scope.this_cell.map(|slot| hidden[slot as usize]);
        self.funcs[0].callee = scope.callee.map(|slot| hidden[slot as usize]);
        let privates = private.iter().zip(&scope.private);
        let privates = privates.map(|(name, (_, slot))| (*name, hidden[*slot as usize]));
        self.classes.push(privates.collect());

        // A sloppy eval's `var`s and functions are its caller's, found by their names.
        let mut symbols: Vec<SymbolId> = self
            .scoping()
            .get_bindings(root)
            .values()
            .copied()
            .collect();
        symbols.sort_unstable();
        let vars: Vec<SymbolId> = match strict {
            true => Vec::new(),
            false => symbols
                .into_iter()
                .filter(|s| !self.is_lexical(*s))
                .collect(),
        };
        let mut globals = Globals {
            deletable: true,
            ..Globals::default()
        };
        let functions: Vec<SymbolId> = program
            .body
            .iter()
            .filter_map(|statement| {
                super::declared_function(statement)?
                    .id
                    .as_ref()?
                    .symbol_id
                    .get()
            })
            .collect();
        let mut declared = Vec::new();
        for symbol in vars {
            let text = self.scoping().symbol_name(symbol);
            let name = self.rt.name(text);
            let region =
                &self.outside.as_ref().expect("an eval's scope").entries[..scope.var_region];
            let clash = region.iter().find_map(|entry| match entry {
                Entry::Binding {
                    name: bound,
                    lexical,
                    ..
                } if bound.atom() == name.atom() => Some(*lexical),
                _ => None,
            });
            let twin = self.blocks.made.contains(&symbol);
            if scope.parameters && text == "arguments" {
                let message = "an eval in parameters may not declare 'arguments'";
                return Err(SyntaxError::new(message, 0));
            }
            if clash == Some(true) {
                if twin {
                    // A function in a block of the eval's has no twin then.
                    self.blocks.twins.retain(|_, made| *made != symbol);
                    continue;
                }
                let message = format!("'{text}' has already been declared");
                return Err(SyntaxError::new(message, 0));
            }
            self.locs[symbol.index()] = Some(Loc::Name);
            self.initialized[symbol.index()] = true;
            match scope.var_object {
                None if functions.contains(&symbol) => globals.functions.push(name),
                None if twin => globals.twins.push(name),
                None => globals.vars.push(name),
                // A binding of the caller's function has the name already.
                Some(_) if clash == Some(false) => {}
                Some(_) => declared.push((symbol, name)),
            }
        }

        let mark = self.enter_scope(root);
        let completion = self.temp();
        let directive = program
            .directives
            .iter()
            .filter(|directive| directive.span.start >= prefix)
            .next_back();
        match directive {
            Some(directive) => {
                let units: Vec<u16> = directive.expression.value.encode_utf16().collect();
                self.load_string(&units, completion);
            }
            None => self.emit(Op::LoadUndefined, &[completion]),
        }
        self.f().completion = Some(completion);
        if let Some(object) = self.outside.as_ref().and_then(|outside| outside.var_object) {
            let object = self.hidden(object);
            for (symbol, name) in &declared {
                if !functions.contains(symbol) {
                    let constant = self.f().b.constant(Constant::Name(name.clone()));
                    self.emit(Op::ScopeDeclare, &[object, constant]);
                }
            }
        }
        match strict {
            true => self.hoist(&program.body, false)?,
            false => self.eval_hoist(&program.body)?,
        }
        self.run(&program.body)?;
        self.emit(Op::Return, &[completion]);
        self.exit_scope(root, mark);

        let Func { b, .. } = self.funcs.pop().expect("the eval's code");
        let assembled = b.assemble(program.span.start);
        let name = JsString::from_str(&mut self.rt.heap, "");
        Ok(self.rt.heap.alloc(Code {
            bytes: assembled.bytes,
            constants: assembled.constants,
            registers: assembled.registers,
            params: 0,
            length: 0,
            all_args: false,
            handlers: assembled.handlers,
            positions: assembled.positions,
            feedback: assembled.feedback,
            callees: assembled.callees,
            strict,
            kind: CodeKind::Eval,
            name,
            source: self.source.clone(),
            span: (program.span.start, program.span.end),
            globals,
        }))
    }

    /// Binds the function declarations of a sloppy eval's code: the caller's global
    /// object takes them, or its function's variable of the name, or its function's
    /// object of eval variables.
    fn eval_hoist(&mut self, body: &[Statement<'a>]) -> Compiled {
        for statement in body {
            let Some(function) = super::declared_function(statement) else {
                continue;
            };
            let mark = self.f().b.top;
            let object = self.temp();
            self.function_object(function, CodeKind::Function, &[], function.span, object)?;
            let name = function
                .id
                .as_ref()
                .expect("a declaration has a name")
                .name
                .as_str();
            let constant = self.name_const(name);
            let atom = self.rt.name(name).atom();
            let outside = self.outside.as_ref().expect("an eval's scope");
            let region = &outside.entries[..outside.var_region];
            let bound = region.iter().find_map(|entry| match entry {
                Entry::Binding { name, hidden, .. } if name.atom() == atom => Some(*hidden),
                _ => None,
            });
            match (outside.var_object, bound) {
                (None, _) => self.emit(Op::DefineGlobalFunction, &[constant, object]),
                (Some(_), Some(hidden)) => {
                    let cell = self.hidden(hidden);
                    self.emit(Op::StoreRef, &[cell, object]);
                }
                (Some(var_object), None) => {
                    let var_object = self.hidden(var_object);
                    self.emit(Op::ScopeDefine, &[var_object, constant, object]);
                }
            }
            self.f().b.top = mark;
        }
        Ok(())
    }
}
