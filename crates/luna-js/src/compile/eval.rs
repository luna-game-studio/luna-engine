//! `eval` and functions made from text: the scope a direct eval's call describes for the
//! code it compiles, that code, the `with` statement, and the code of a function the
//! constructors of functions make.

use std::collections::HashMap;
use std::rc::Rc;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_semantic::{ScopeFlags, ScopeId, SymbolFlags, SymbolId};

use super::func::{Body, Definition};
use super::{Compiled, Compiler, Func, Loc, Outer, Outside, utf16};
use crate::bytecode::{
    Code, CodeKind, Constant, EvalBinding, EvalNode, EvalScope, Globals, Op, Reg, Source,
};
use crate::front::{self, Goal, SyntaxError};
use crate::heap::Ref;
use crate::runtime::Runtime;
use crate::string::JsString;

/// What makes strict the code of an eval that strict code calls.
const STRICT: &str = "\"use strict\";";

/// The code of an eval and the caller's registers whose values it captures.
pub(crate) type EvalCode = (Ref<Code>, Vec<u32>);

/// Compiles `text`, the code of an eval called in the source `name`, in the scope `scope`
/// describes; `super_property` says whether its code may use `super.x`.
pub(crate) fn compile_eval(
    rt: &mut Runtime,
    name: &str,
    given: &JsString,
    scope: &EvalScope,
    super_property: bool,
) -> Result<EvalCode, (SyntaxError, Ref<Source>)> {
    let prefix = if scope.strict { STRICT } else { "" };
    let mut text = front::Text::default();
    text.push_str(prefix);
    let hashbang = (given.unit(0), given.unit(1)) == (Some(b'#'.into()), Some(b'!'.into()));
    match hashbang && !prefix.is_empty() {
        // A hashbang comment starts the text only: after the prefix it is a line's comment.
        true => {
            text.push_str("//");
            text.push_units(given.units().skip(2));
        }
        false => text.push_units(given.units()),
    }
    let source = rt.heap.alloc(Source::of_units(name, text));
    let text = &source.text;
    let allocator = Allocator::default();
    let compiled = (|| {
        let has_private = |name: &str| {
            let mut chain = scope.chain.iter().flat_map(|node| node.chain());
            chain.any(|node| node.private.contains_key(name))
        };
        let context = front::Context {
            new_target: scope.new_target,
            super_property,
            super_call: scope.super_call,
            private: Some(&has_private),
        };
        let program = front::parse_in(&allocator, text, Goal::Script, &context)
            .map_err(|error| at_lone(error, &source))?;
        let mut semantic = front::analyze_in(&program, &context)?;
        let blocks = front::block_functions(semantic.scoping_mut(), &program);
        let mut compiler = Compiler::new(rt, &semantic, blocks, source.clone(), &program);
        compiler.eval(&program, scope, prefix.len() as u32)
    })();
    compiled.map_err(|error| (error, source))
}

/// Compiles `text`, the source of a function the constructor of functions made: one
/// declaration of a function of `kind`, whose parameters are between `open` and `close`
/// and whose body starts at `body`, or a `SyntaxError`.
pub(crate) fn compile_function(
    rt: &mut Runtime,
    text: front::Text,
    kind: CodeKind,
    (open, close, body): (u32, u32, u32),
) -> Result<Ref<Code>, (SyntaxError, Ref<Source>)> {
    let source = rt.heap.alloc(Source::of_units("anonymous", text));
    let text = &source.text;
    let allocator = Allocator::default();
    let compiled = (|| {
        let program = front::parse(&allocator, text, Goal::Script)
            .map_err(|error| at_lone(error, &source))?;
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

/// A parse error at the escape of a lone surrogate is about the code unit, which starts
/// no token.
fn at_lone(error: SyntaxError, source: &Source) -> SyntaxError {
    match source.in_escape(error.offset) {
        true => SyntaxError {
            message: "unexpected character".to_string(),
            ..error
        },
        false => error,
    }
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
            let scope = self.eval_scope(site)?;
            let constant = self.f().b.constant(Constant::Eval(Box::new(scope)));
            self.position(call.span);
            self.emit(Op::CallEvalArray, &[dst, callee, this, array, constant]);
            return Ok(());
        }
        let (callee, this, first) = self.call_parts(call)?;
        self.direct_eval(call, site, dst, [callee, this, first])
    }

    /// `return eval(…)` in strict code: a tail call unless what `eval` is is the realm's.
    pub(super) fn tail_eval(&mut self, call: &CallExpression<'a>, site: ScopeId) -> Compiled {
        let (callee, this, first) = self.call_parts(call)?;
        let other = self.label();
        self.jump(Op::JumpIfNotEval, Some(callee), other);
        let result = self.temp();
        self.direct_eval(call, site, result, [callee, this, first])?;
        self.emit(Op::Return, &[result]);
        self.bind(other);
        let count = call.arguments.len() as u32;
        self.emit(Op::TailCall, &[callee, this, first, count]);
        self.name_callee(&call.callee);
        Ok(())
    }

    /// The call of `eval` whose function, `this` and first argument are in `parts`.
    fn direct_eval(
        &mut self,
        call: &CallExpression<'a>,
        site: ScopeId,
        dst: Reg,
        parts: [Reg; 3],
    ) -> Compiled {
        let [callee, this, first] = parts;
        let scope = self.eval_scope(site)?;
        let constant = self.f().b.constant(Constant::Eval(Box::new(scope)));
        self.position(call.span);
        let count = call.arguments.len() as u32;
        self.emit(Op::CallEval, &[dst, callee, this, first, count, constant]);
        Ok(())
    }

    /// What the code of a direct eval called in `site` reaches: the scopes around it,
    /// each made once for the function and shared by the calls in it.
    fn eval_scope(&mut self, site: ScopeId) -> Compiled<EvalScope> {
        let scoping = self.scoping();
        let root = scoping.root_scope_id();
        let var_scope = front::function_scope(scoping, site);
        let mut own = 0;
        let chain = self.eval_node(site, &mut own)?;
        let var_region = chain.as_ref().map_or(0, |node| node.region);
        let strict = self.f().strict;
        let own_object = self
            .dynamic
            .iter()
            .rfind(|(object, _)| *object == var_scope);
        let own_object = own_object.filter(|_| !strict && var_scope != root);
        let mut var_object = own_object.map(|(_, id)| *id).map(|id| self.hidden(id));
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
            (new_target, super_call) = (outside.new_target, outside.super_call);
            if var_scope == root && !strict {
                var_object = outside.var_object.map(|id| self.hidden(id));
            }
        }
        let this_cell = self.funcs[this].this_cell.map(|id| self.hidden(id));
        let callee = match self.funcs[this].kind {
            CodeKind::Script => None,
            _ if top => None,
            CodeKind::Eval if self.funcs[this].callee.is_none() => None,
            _ => Some(self.super_function()),
        };
        let f = self.f();
        let parameters = f.in_params && !f.kind.is_arrow() && f.arguments.is_some();
        let field = match &self.outside {
            Some(outside) => outside.field,
            None => self.funcs[this].in_field,
        };
        Ok(EvalScope {
            field,
            parameters,
            strict,
            chain,
            var_region,
            var_object,
            this_cell,
            callee,
            new_target,
            super_call,
            late: 0,
            own,
        })
    }

    /// The scope `scope` and those around it as the function being compiled reaches them,
    /// made the first time a call in them asks; `own` adds the bytes of what is made.
    fn eval_node(&mut self, scope: ScopeId, own: &mut u64) -> Compiled<Option<Rc<EvalNode>>> {
        // Only the parameters and the function's own name are in scope in the parameters:
        // the body's declarations are in a scope of their own.
        let in_params = self.funcs.iter().any(|f| f.scope == scope && f.in_params);
        if let Some(node) = self.f().eval_nodes.get(&(scope, in_params)) {
            return Ok(Some(node.clone()));
        }
        let mut parent = match self.scoping().scope_parent_id(scope) {
            Some(parent) => self.eval_node(parent, own)?,
            None => self.outer_node(own)?,
        };
        let mut symbols: Vec<SymbolId> = self
            .scoping()
            .get_bindings(scope)
            .values()
            .copied()
            .collect();
        symbols.sort_unstable();
        let parameter = |c: &Self, symbol: &SymbolId| {
            c.late_params[symbol.index()] || c.callee_names[symbol.index()]
        };
        // The objects of the evals of the scope, the innermost first: with parameters that
        // are not plain, the body's, then the parameters'.
        let mut objects: Vec<u32> = self
            .dynamic
            .iter()
            .rev()
            .filter(|(object, _)| *object == scope)
            .map(|(_, id)| *id)
            .collect();
        // In the body of a function whose parameters are not plain, the parameters are a
        // scope around the body's, outside the variables an eval of the body may declare.
        let apart = !in_params
            && symbols
                .iter()
                .any(|symbol| self.late_params[symbol.index()]);
        if apart {
            let params: Vec<SymbolId> = symbols
                .iter()
                .copied()
                .filter(|symbol| parameter(self, symbol))
                .collect();
            let mut bindings = self.eval_bindings(&params, true);
            self.eval_arguments(scope, &mut bindings);
            let around: Vec<Reg> = objects
                .pop()
                .into_iter()
                .map(|id| self.hidden(id))
                .collect();
            parent =
                Some(self.made_node(bindings, around, HashMap::new(), u32::MAX, parent, own)?);
            // A parameter that the body declares again is a binding of the body's too.
            symbols
                .retain(|symbol| !parameter(self, symbol) || self.param_cells.contains_key(symbol));
        } else if in_params {
            symbols.retain(|symbol| parameter(self, symbol));
        }
        let mut bindings = self.eval_bindings(&symbols, !apart);
        if !apart {
            self.eval_arguments(scope, &mut bindings);
        }
        let inner = self.class_inner.iter().find(|(class, ..)| *class == scope);
        if let Some(&(_, symbol, hidden)) = inner {
            let name = self.rt.name(self.scoping().symbol_name(symbol));
            let register = self.hidden(hidden);
            let binding = EvalBinding {
                name: name.clone(),
                register,
                lexical: true,
                constant: true,
                quiet: false,
            };
            bindings.insert(name.atom(), binding);
        }
        let objects: Vec<Reg> = objects.into_iter().map(|id| self.hidden(id)).collect();
        let mut private = HashMap::new();
        let names = self.class_privates.get(&scope).cloned().unwrap_or_default();
        for (name, id) in names {
            private.insert(name.to_string(), self.hidden(id));
        }
        let var_scope = front::function_scope(self.scoping(), scope).index() as u32;
        let node = self.made_node(bindings, objects, private, var_scope, parent, own)?;
        self.f().eval_nodes.insert((scope, in_params), node.clone());
        Ok(Some(node))
    }

    /// The bindings of `symbols` that live in variable references, by name. With
    /// `parameters`, a parameter is the parameters' binding, whose reads are checked until it
    /// is bound; else it is the body's binding of the name.
    fn eval_bindings(
        &mut self,
        symbols: &[SymbolId],
        parameters: bool,
    ) -> HashMap<crate::atom::Atom, EvalBinding> {
        let mut bindings = HashMap::new();
        for &symbol in symbols {
            let index = symbol.index();
            let register = match (parameters, self.param_cells.get(&symbol), self.locs[index]) {
                (true, Some(&hidden), _) => self.hidden(hidden),
                (_, _, Some(Loc::Cell(_))) => self.cell_of(Outer::Symbol(symbol)),
                _ => continue,
            };
            let flags = self.scoping().symbol_flags(symbol);
            let name = self.rt.name(self.scoping().symbol_name(symbol));
            let import = flags.contains(SymbolFlags::Import);
            let lexical = match parameters {
                true => self.is_lexical(symbol),
                false => flags.intersects(SymbolFlags::BlockScopedVariable | SymbolFlags::Class),
            };
            let binding = EvalBinding {
                name: name.clone(),
                register,
                lexical: lexical || import,
                constant: flags.contains(SymbolFlags::ConstVariable)
                    || import
                    || self.class_names.contains(&symbol),
                quiet: self.callee_names[index],
            };
            bindings.insert(name.atom(), binding);
        }
        bindings
    }

    /// Adds the binding of `arguments` of the function of `scope`, when it has one and no
    /// binding of the name is there already.
    fn eval_arguments(
        &mut self,
        scope: ScopeId,
        bindings: &mut HashMap<crate::atom::Atom, EvalBinding>,
    ) {
        let flags = self.scoping().scope_flags(scope);
        let function = flags.contains(ScopeFlags::Function) && !flags.contains(ScopeFlags::Arrow);
        if !function || scope == self.scoping().root_scope_id() {
            return;
        }
        let name = self.rt.name("arguments");
        let has = self
            .funcs
            .iter()
            .any(|f| f.scope == scope && f.arguments.is_some());
        if has && !bindings.contains_key(&name.atom()) {
            let register = self.cell_of(Outer::Arguments(scope));
            let binding = EvalBinding {
                name: name.clone(),
                register,
                lexical: false,
                constant: false,
                quiet: false,
            };
            bindings.insert(name.atom(), binding);
        }
    }

    /// A scope of [`Compiler::eval_node`]'s, charged a unit for it and for each of its
    /// names.
    fn made_node(
        &mut self,
        bindings: HashMap<crate::atom::Atom, EvalBinding>,
        objects: Vec<Reg>,
        private: HashMap<String, Reg>,
        var_scope: u32,
        parent: Option<Rc<EvalNode>>,
        own: &mut u64,
    ) -> Compiled<Rc<EvalNode>> {
        self.charge(1 + (bindings.len() + private.len()) as u64)?;
        let region = match &parent {
            Some(parent) if parent.var_scope == var_scope => parent.region + 1,
            _ => 1,
        };
        let node = EvalNode {
            bindings,
            objects,
            private,
            var_scope,
            region,
            parent,
        };
        *own += node.size();
        Ok(Rc::new(node))
    }

    /// In an eval's code: the scopes of the eval's caller, as the function being compiled
    /// reaches them, made the first time a call of `eval` in it asks.
    fn outer_node(&mut self, own: &mut u64) -> Compiled<Option<Rc<EvalNode>>> {
        if let Some(made) = &self.f().outer_node {
            return Ok(made.clone());
        }
        let Some(outside) = &self.outside else {
            return Ok(None);
        };
        let (chain, region) = (outside.chain.clone(), outside.var_region);
        let nodes: Vec<&EvalNode> = chain.iter().flat_map(|node| node.chain()).collect();
        // The caller's variable scope, when the eval's own is its root, is the eval's.
        let root = self.scoping().root_scope_id().index() as u32;
        let mut made = None;
        for (index, node) in nodes.iter().enumerate().rev() {
            let mut bindings = HashMap::new();
            for (atom, binding) in &node.bindings {
                let id = self.outside_value(binding.register);
                let register = self.hidden(id);
                let binding = EvalBinding {
                    name: binding.name.clone(),
                    register,
                    ..*binding
                };
                bindings.insert(*atom, binding);
            }
            let mut objects = Vec::new();
            for object in &node.objects {
                let id = self.outside_value(*object);
                objects.push(self.hidden(id));
            }
            let mut private = HashMap::new();
            for (name, register) in &node.private {
                let id = self.outside_value(*register);
                private.insert(name.clone(), self.hidden(id));
            }
            let var_scope = match (index as u32) < region {
                true => root,
                false => u32::MAX,
            };
            made = Some(self.made_node(bindings, objects, private, var_scope, made, own)?);
        }
        self.f().outer_node = Some(made.clone());
        Ok(made)
    }

    /// The code of an eval, in the scope `scope` describes; its source starts with
    /// `prefix` bytes the eval was not given. Gives the registers of the caller its
    /// function captures, in order.
    fn eval(
        &mut self,
        program: &Program<'a>,
        scope: &EvalScope,
        prefix: u32,
    ) -> Compiled<EvalCode> {
        let root = program
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        let strict = self.scoping().scope_flags(root).is_strict_mode();
        self.funcs.push(Func::new(root, strict, CodeKind::Eval));
        self.outside = Some(Outside {
            chain: scope.chain.clone(),
            late: scope.late,
            var_region: scope.var_region,
            var_object: None,
            new_target: scope.new_target,
            super_call: scope.super_call,
            field: scope.field,
            captured: HashMap::new(),
            regs: Vec::new(),
        });
        let var_object = scope
            .var_object
            .map(|register| self.outside_value(register));
        self.outside.as_mut().expect("an eval's scope").var_object = var_object;
        if scope.field && !self.functions_naming_arguments_at_top().is_empty() {
            let message = "an eval in a class field's value may not name 'arguments'";
            return Err(SyntaxError::new(message, 0));
        }
        self.funcs[0].this_cell = scope.this_cell.map(|r| self.outside_value(r));
        self.funcs[0].callee = scope.callee.map(|r| self.outside_value(r));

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
            let clash = self
                .in_var_region(scope, name.atom())
                .map(|binding| binding.lexical);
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
            .rfind(|directive| directive.span.start >= prefix);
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
            false => self.eval_hoist(&program.body, scope)?,
        }
        self.run(&program.body)?;
        self.emit(Op::Return, &[completion]);
        self.exit_scope(root, mark);

        let Func { b, .. } = self.funcs.pop().expect("the eval's code");
        let assembled = b.assemble(program.span.start);
        let name = JsString::from_str(&mut self.rt.heap, "");
        let code = self.rt.heap.alloc(Code {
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
        });
        let regs = std::mem::take(&mut self.outside.as_mut().expect("an eval's scope").regs);
        Ok((code, regs))
    }

    /// The binding `atom` of the caller's variable scope, the innermost first.
    fn in_var_region<'s>(
        &self,
        scope: &'s EvalScope,
        atom: crate::atom::Atom,
    ) -> Option<&'s EvalBinding> {
        let nodes = scope.chain.iter().flat_map(|node| node.chain());
        let mut region = nodes.take(scope.var_region as usize);
        region.find_map(|node| node.bindings.get(&atom))
    }

    /// Binds the function declarations of a sloppy eval's code: the caller's global
    /// object takes them, or its function's variable of the name, or its function's
    /// object of eval variables.
    fn eval_hoist(&mut self, body: &[Statement<'a>], scope: &EvalScope) -> Compiled {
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
            let bound = self
                .in_var_region(scope, atom)
                .map(|binding| binding.register);
            let var_object = self.outside.as_ref().and_then(|outside| outside.var_object);
            match (var_object, bound) {
                (None, _) => self.emit(Op::DefineGlobalFunction, &[constant, object]),
                (Some(_), Some(register)) => {
                    let hidden = self.outside_value(register);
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
