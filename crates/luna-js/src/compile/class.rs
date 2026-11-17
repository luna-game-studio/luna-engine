//! Classes: their constructors, methods, fields, private names and static blocks, and
//! `super`.

use oxc_ast::ast::*;
use oxc_span::GetSpan;

use super::func::{Body, Definition};
use super::{Compiled, Compiler, utf16};
use crate::bytecode::{CodeKind, Op, Reg};

/// What a class is called.
#[derive(Clone, Copy)]
pub(super) enum ClassName<'b> {
    /// These code units, unless the class has a name of its own.
    Units(&'b [u16]),
    /// The property key in this register: the class is defined under a computed key.
    Key(Reg),
}

/// The key of a field.
enum FieldKey<'b> {
    /// A key the source spells out, in UTF-16 code units.
    Name(Vec<u16>),
    /// A computed key: the hidden value it was evaluated to.
    Computed(u32),
    /// A private name, spelled without its `#`, and the hidden value that is it.
    Private(&'b str, u32),
}

/// What a class's instance or static initializer does, in order.
enum Init<'a, 'b> {
    Field(FieldKey<'b>, Option<&'b Expression<'a>>),
    /// A private method, getter (1) or setter (2): the hidden values of its private name
    /// and of its function.
    Method(u32, u32, u32),
    Block(&'b StaticBlock<'a>),
}

impl<'a> Compiler<'a, '_> {
    /// Compiles a class definition and leaves its constructor in `dst`. The binding of its
    /// name inside it, when it has one, is initialised before its static fields and blocks
    /// run; a declaration's binding outside it, once they have run.
    pub(super) fn class(&mut self, class: &Class<'a>, name: ClassName<'_>, dst: Reg) -> Compiled {
        if let Some(decorator) = class.decorators.first() {
            return self.unsupported("a decorator", decorator.span);
        }
        let scope = class
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        // All of a class is strict code.
        let strict = std::mem::replace(&mut self.f().strict, true);
        let mark = self.enter_scope(scope);
        let symbol = class.id.as_ref().and_then(|id| id.symbol_id.get());
        // Inside a class declaration its name is a binding of its own, apart from the one
        // the declaration makes outside, which is initialised once the class is defined.
        let inner = symbol.filter(|_| class.is_declaration()).map(|symbol| {
            let cell = self.temp();
            self.emit(Op::NewRefUninit, &[cell]);
            (scope, symbol, self.hide(cell))
        });
        self.class_inner.extend(inner);
        let constant_name = symbol.filter(|_| inner.is_none());
        self.class_names.extend(constant_name);
        let compiled = self.class_body(class, name, inner.map(|(_, _, hidden)| hidden), dst);
        if inner.is_some() {
            self.class_inner.pop();
        }
        if constant_name.is_some() {
            self.class_names.pop();
        }
        self.classes.pop();
        self.f().strict = strict;
        compiled?;
        if let (Some(_), Some(id)) = (inner, &class.id) {
            let (symbol, binding) = self.binding(id);
            self.initialize(symbol, binding, dst);
        }
        self.exit_scope(scope, mark);
        Ok(())
    }

    /// Compiles what [`Compiler::class`] does inside the class's scope; `inner` is the
    /// hidden value of the variable reference of a declaration's own binding of its name.
    fn class_body(
        &mut self,
        class: &Class<'a>,
        name: ClassName<'_>,
        inner: Option<u32>,
        dst: Reg,
    ) -> Compiled {
        // Each private name is made before anything of the class runs.
        let mut privates: Vec<(&'a str, u32)> = Vec::new();
        for element in &class.body.body {
            let key = match element {
                ClassElement::MethodDefinition(method) => &method.key,
                ClassElement::PropertyDefinition(field) => &field.key,
                ClassElement::StaticBlock(_) => continue,
                ClassElement::AccessorProperty(accessor) => {
                    self.classes.push(privates);
                    return self.unsupported("an auto-accessor", accessor.span);
                }
                ClassElement::TSIndexSignature(signature) => {
                    self.classes.push(privates);
                    return self.unsupported("TypeScript", signature.span);
                }
            };
            if let PropertyKey::PrivateIdentifier(private) = key
                && !privates
                    .iter()
                    .any(|(name, _)| *name == private.name.as_str())
            {
                let register = self.temp();
                let description = self.name_const(&format!("#{}", private.name));
                self.emit(Op::NewPrivateName, &[register, description]);
                let id = self.hide(register);
                privates.push((private.name.as_str(), id));
            }
        }
        self.class_privates
            .insert(scope_of(class), privates.clone());
        self.classes.push(privates);

        let (prototype, parent) = (self.temp(), self.temp());
        match class.heritage.as_ref().map(|heritage| &heritage.expression) {
            Some(heritage) => {
                let value = self.value(heritage)?;
                self.position(heritage.span());
                self.emit(Op::ClassHeritage, &[prototype, parent, value]);
                self.emit(Op::NewObjectProto, &[prototype, prototype]);
            }
            None => {
                self.emit(Op::NewObject, &[prototype]);
                self.emit(Op::LoadUndefined, &[parent]);
            }
        }

        let derived = class.heritage.is_some();
        let kind = match derived {
            true => CodeKind::DerivedConstructor,
            false => CodeKind::BaseConstructor,
        };
        let own = class.id.as_ref().map(|id| utf16(id.name.as_str()));
        let called = match (&own, name) {
            (Some(own), _) => own.as_slice(),
            (None, ClassName::Units(units)) => units,
            (None, ClassName::Key(_)) => &[],
        };
        let constructor = class.body.body.iter().find_map(|element| match element {
            ClassElement::MethodDefinition(method)
                if method.kind == MethodDefinitionKind::Constructor =>
            {
                Some(method)
            }
            _ => None,
        });
        let function = self.temp();
        match constructor {
            Some(method) => {
                let Some(body) = &method.value.body else {
                    return self.unsupported("TypeScript", method.span);
                };
                let definition = Definition {
                    kind,
                    scope: method
                        .value
                        .scope_id
                        .get()
                        .expect("the analysis numbers each scope"),
                    params: &method.value.params,
                    body: Body::Statements(body),
                    span: class.span,
                    name: called,
                    id: None,
                };
                self.closure(definition, function)?;
            }
            None => {
                let compiled = self.synthetic(scope_of(class), kind, called, class.span, |c| {
                    c.default_constructor(derived);
                    Ok(())
                });
                let (code, captures) = compiled?;
                self.emit_closure(code, captures, function);
            }
        }
        if let (None, ClassName::Key(key)) = (&own, name) {
            self.emit(Op::SetFunctionName, &[function, key, 0]);
        }
        self.emit(Op::MakeClass, &[function, parent, prototype]);

        let (mut instance, mut statics, mut static_methods) = (Vec::new(), Vec::new(), Vec::new());
        for element in &class.body.body {
            match element {
                ClassElement::MethodDefinition(method)
                    if method.kind != MethodDefinitionKind::Constructor =>
                {
                    let target = if method.r#static { function } else { prototype };
                    let kind = match method.kind {
                        MethodDefinitionKind::Get => 1,
                        MethodDefinitionKind::Set => 2,
                        _ => 0,
                    };
                    let prefix = utf16(["", "get ", "set "][kind as usize]);
                    let mut span = method.span;
                    if method.r#static {
                        // A method's source does not have the `static` before it.
                        span.start = after_static(self.semantic.source_text(), span.start);
                    }
                    if let PropertyKey::PrivateIdentifier(private) = &method.key {
                        // The function stays in its register for the initializers.
                        let value = self.temp();
                        let called = [prefix, utf16(&format!("#{}", private.name))].concat();
                        self.function_object(
                            &method.value,
                            CodeKind::Method,
                            &called,
                            span,
                            value,
                        )?;
                        self.emit(Op::SetHome, &[value, target]);
                        let name = self.private_name(private.name.as_str());
                        match method.r#static {
                            true => static_methods.push((name, value, kind)),
                            false => {
                                let function = self.hide(value);
                                instance.push(Init::Method(name, function, kind));
                            }
                        }
                        continue;
                    }
                    let mark = self.f().b.top;
                    let literal = self.literal_key(&method.key, method.computed)?;
                    let key = self.temp();
                    match &literal {
                        Some(units) => self.load_string(units, key),
                        None => {
                            self.expr(method.key.to_expression(), key)?;
                            self.emit(Op::ToPropertyKey, &[key, key]);
                        }
                    }
                    let value = self.temp();
                    let called = [prefix, literal.clone().unwrap_or_default()].concat();
                    self.function_object(&method.value, CodeKind::Method, &called, span, value)?;
                    if literal.is_none() {
                        self.emit(Op::SetFunctionName, &[value, key, kind]);
                    }
                    self.emit(Op::SetHome, &[value, target]);
                    self.emit(Op::DefineMethod, &[target, key, value, kind]);
                    self.f().b.top = mark;
                }
                ClassElement::PropertyDefinition(field) => {
                    let key = match &field.key {
                        PropertyKey::PrivateIdentifier(private) => {
                            let name = private.name.as_str();
                            FieldKey::Private(name, self.private_name(name))
                        }
                        key => match self.literal_key(key, field.computed)? {
                            Some(units) => FieldKey::Name(units),
                            None => {
                                // A computed key is evaluated with the class, and kept.
                                let register = self.temp();
                                self.expr(key.to_expression(), register)?;
                                self.emit(Op::ToPropertyKey, &[register, register]);
                                FieldKey::Computed(self.hide(register))
                            }
                        },
                    };
                    let init = Init::Field(key, field.value.as_ref());
                    match field.r#static {
                        true => statics.push(init),
                        false => instance.push(init),
                    }
                }
                ClassElement::StaticBlock(block) => statics.push(Init::Block(block)),
                _ => {}
            }
        }

        if !instance.is_empty() {
            // Private methods come before any field.
            instance.sort_by_key(|init| !matches!(init, Init::Method(..)));
            let initializer = self.temp();
            self.initializer(class, &instance, initializer)?;
            self.emit(Op::SetHome, &[initializer, prototype]);
            self.emit(Op::SetFields, &[function, initializer]);
        }
        for (name, method, kind) in static_methods {
            let name = self.hidden(name);
            self.emit(Op::AddPrivateMethod, &[function, name, method, kind]);
        }
        match (&class.id, inner) {
            (Some(_), Some(hidden)) => {
                let cell = self.hidden(hidden);
                self.emit(Op::StoreRef, &[cell, function]);
            }
            (Some(id), None) => {
                let (symbol, binding) = self.binding(id);
                self.initialize(symbol, binding, function);
            }
            (None, _) => {}
        }
        if !statics.is_empty() {
            let initializer = self.temp();
            self.initializer(class, &statics, initializer)?;
            self.emit(Op::SetHome, &[initializer, function]);
            self.emit(
                Op::Call,
                &[initializer, initializer, function, initializer, 0],
            );
        }
        self.emit(Op::Move, &[dst, function]);
        Ok(())
    }

    /// The hidden value that is the private name `name` where the code being compiled is.
    fn private_name(&mut self, name: &str) -> u32 {
        let mut classes = self.classes.iter().rev().flatten();
        if let Some((_, id)) = classes.find(|(private, _)| *private == name) {
            return *id;
        }
        // In an eval's code: a class around the eval's call.
        let chain = self
            .outside
            .as_ref()
            .and_then(|outside| outside.chain.clone());
        let found = chain
            .iter()
            .flat_map(|node| node.chain())
            .find_map(|node| node.private.get(name).copied());
        let register = found.expect("the analysis checks that a private name is declared");
        self.outside_value(register)
    }

    /// A class's constructor when it has none in its source: a base class's gives a new
    /// instance its fields, a derived class's passes its arguments to the class it extends.
    fn default_constructor(&mut self, derived: bool) {
        let (function, this) = (self.temp(), self.temp());
        self.emit(Op::LoadCallee, &[function]);
        if derived {
            let (parent, args, target) = (self.temp(), self.temp(), self.temp());
            self.emit(Op::SuperConstructor, &[parent, function]);
            self.emit(Op::CreateRest, &[args, 0]);
            self.emit(Op::LoadNewTarget, &[target]);
            self.emit(Op::SuperConstruct, &[this, parent, target, args]);
        } else {
            self.emit(Op::LoadThis, &[this]);
        }
        self.initialize_fields(function, this);
        self.emit(Op::Return, &[this]);
    }

    /// The function that runs a class's field initializers, private methods and static
    /// blocks on its `this`, in `dst`.
    fn initializer(&mut self, class: &Class<'a>, inits: &[Init<'a, '_>], dst: Reg) -> Compiled {
        let compiled = self.synthetic(scope_of(class), CodeKind::Method, &[], class.span, |c| {
            let this = c.temp();
            c.emit(Op::LoadThis, &[this]);
            for init in inits {
                let mark = c.f().b.top;
                match init {
                    Init::Method(name, function, kind) => {
                        let (name, function) = (c.hidden(*name), c.hidden(*function));
                        c.emit(Op::AddPrivateMethod, &[this, name, function, *kind]);
                    }
                    Init::Field(key, value) => c.field(this, key, *value)?,
                    Init::Block(block) => {
                        let scope = block
                            .scope_id
                            .get()
                            .expect("the analysis numbers each scope");
                        let compiled = c.synthetic(scope, CodeKind::Method, &[], block.span, |c| {
                            let mark = c.enter_scope(scope);
                            c.statements(&block.body)?;
                            c.exit_scope(scope, mark);
                            let result = c.temp();
                            c.emit(Op::LoadUndefined, &[result]);
                            c.emit(Op::Return, &[result]);
                            Ok(())
                        });
                        let (code, captures) = compiled?;
                        let function = c.temp();
                        c.emit_closure(code, captures, function);
                        c.emit(Op::SetHome, &[function, this]);
                        c.emit(Op::Call, &[function, function, this, function, 0]);
                    }
                }
                c.f().b.top = mark;
            }
            let result = c.temp();
            c.emit(Op::LoadUndefined, &[result]);
            c.emit(Op::Return, &[result]);
            Ok(())
        });
        let (code, captures) = compiled?;
        self.emit_closure(code, captures, dst);
        Ok(())
    }

    /// Defines a field on the object in `this`.
    fn field(&mut self, this: Reg, key: &FieldKey<'_>, value: Option<&Expression<'a>>) -> Compiled {
        let register = self.temp();
        self.f().in_field = true;
        let value = match (value, key) {
            (None, _) => {
                self.emit(Op::LoadUndefined, &[register]);
                Ok(())
            }
            (Some(value), FieldKey::Computed(id)) => {
                let key = self.hidden(*id);
                self.keyed(value, key, register)
            }
            (Some(value), FieldKey::Name(units)) => self.named(value, units, register),
            (Some(value), FieldKey::Private(name, _)) => {
                self.named(value, &utf16(&format!("#{name}")), register)
            }
        };
        self.f().in_field = false;
        value?;
        match key {
            FieldKey::Name(units) => {
                let key = self.temp();
                self.load_string(units, key);
                self.emit(Op::InitField, &[this, key, register]);
            }
            FieldKey::Computed(id) => {
                let key = self.hidden(*id);
                self.emit(Op::InitField, &[this, key, register]);
            }
            FieldKey::Private(_, id) => {
                let name = self.hidden(*id);
                self.emit(Op::AddPrivate, &[this, name, register]);
            }
        }
        Ok(())
    }

    /// Compiles `e` into `dst` as the value of a property whose computed key is in `key`:
    /// an anonymous function or class is named after the key.
    pub(super) fn keyed(&mut self, e: &Expression<'a>, key: Reg, dst: Reg) -> Compiled {
        match e {
            Expression::ClassExpression(class) if class.id.is_none() => {
                self.class(class, ClassName::Key(key), dst)
            }
            e => {
                self.named(e, &[], dst)?;
                if e.is_anonymous_function_definition() {
                    self.emit(Op::SetFunctionName, &[dst, key, 0]);
                }
                Ok(())
            }
        }
    }

    /// `super(...)`: constructs `this` with the constructor the class extends, and gives it
    /// the class's fields.
    pub(super) fn super_call(&mut self, call: &CallExpression<'a>, dst: Reg) -> Compiled {
        let function = self.super_function();
        let parent = self.temp();
        self.emit(Op::SuperConstructor, &[parent, function]);
        let args = self.argument_array(&call.arguments)?;
        let target = self.temp();
        self.emit(Op::LoadNewTarget, &[target]);
        self.position(call.span);
        self.emit(Op::SuperConstruct, &[dst, parent, target, args]);
        let owner = &self.funcs[self.this_function()];
        let id = owner
            .this_cell
            .expect("the analysis allows super() in a derived constructor");
        let cell = self.hidden(id);
        self.emit(Op::InitThis, &[cell, dst]);
        self.initialize_fields(function, dst);
        Ok(())
    }

    /// `#name in object`.
    pub(super) fn private_in(&mut self, e: &PrivateInExpression<'a>, dst: Reg) -> Compiled {
        let id = self.private_name(e.left.name.as_str());
        let name = self.hidden(id);
        let object = self.value(&e.right)?;
        self.position(e.span);
        self.emit(Op::HasPrivate, &[dst, name, object]);
        Ok(())
    }

    /// The register of the private name `name`, for a member expression.
    pub(super) fn private_register(&mut self, name: &str) -> Reg {
        let id = self.private_name(name);
        self.hidden(id)
    }
}

fn scope_of(class: &Class) -> oxc_semantic::ScopeId {
    class
        .scope_id
        .get()
        .expect("the analysis numbers each scope")
}

/// Where the source of a static class element starts without its `static`: after the
/// keyword and the white space and comments that follow it.
fn after_static(text: &str, start: u32) -> u32 {
    let mut rest = &text[start as usize + "static".len()..];
    loop {
        rest = rest.trim_start();
        if let Some(comment) = rest.strip_prefix("/*") {
            rest = comment.split_once("*/").map_or("", |(_, after)| after);
        } else if let Some(comment) = rest.strip_prefix("//") {
            let end = comment.find(['\n', '\r', '\u{2028}', '\u{2029}']);
            rest = &comment[end.unwrap_or(comment.len())..];
        } else {
            break;
        }
    }
    (text.len() - rest.len()) as u32
}
