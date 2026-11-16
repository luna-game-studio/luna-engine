//! Modules: their import and export entries, the function that makes their function
//! declarations at the link, and their body.

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::{ScopeFlags, SymbolFlags, SymbolId};

use super::class::ClassName;
use super::{Compiled, Compiler, Func, Loc, utf16};
use crate::atom::Name;
use crate::bytecode::{Code, CodeKind, Globals, Op, Reg};
use crate::heap::Ref;
use crate::module::{ModuleInfo, Request, Slot};
use crate::string::JsString;

/// Whether a module awaits at its top level: an `await` or a `for await` outside every
/// function, also in a class's computed key.
#[derive(Default)]
struct TopLevelAwait(bool);

impl<'a> Visit<'a> for TopLevelAwait {
    fn visit_await_expression(&mut self, _: &AwaitExpression<'a>) {
        self.0 = true;
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.0 |= it.r#await;
        walk::walk_for_of_statement(self, it);
    }

    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}

    fn visit_static_block(&mut self, _: &StaticBlock<'a>) {}

    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
        if it.computed {
            self.visit_property_key(&it.key);
        }
    }

    fn visit_accessor_property(&mut self, it: &AccessorProperty<'a>) {
        if it.computed {
            self.visit_property_key(&it.key);
        }
    }

    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        if it.computed {
            self.visit_property_key(&it.key);
        }
    }
}

/// The text of a string literal, a lone surrogate as U+FFFD.
fn js_text(units: impl Iterator<Item = u16>) -> String {
    String::from_utf16_lossy(&units.collect::<Vec<u16>>())
}

/// The text of an export or import name.
fn export_name<'a>(name: &ModuleExportName<'a>) -> &'a str {
    name.name().as_str()
}

impl<'a> Compiler<'a, '_> {
    /// Compiles a module: its records' entries, the function that makes its function
    /// declarations, and its body.
    pub(super) fn module(&mut self, program: &Program<'a>) -> Compiled<(Ref<Code>, ModuleInfo)> {
        let root = self.scoping().root_scope_id();
        let mut symbols: Vec<SymbolId> = self
            .scoping()
            .get_bindings(root)
            .values()
            .copied()
            .collect();
        symbols.sort_unstable();
        let slot_of = |symbol: SymbolId| {
            symbols
                .iter()
                .position(|s| *s == symbol)
                .expect("a binding of the module") as u32
        };
        let mut slots: Vec<Slot> = symbols
            .iter()
            .map(|symbol| {
                let flags = self.scoping().symbol_flags(*symbol);
                if flags.contains(SymbolFlags::Import) {
                    Slot::Import
                } else if self.is_lexical(*symbol) {
                    Slot::Lexical
                } else {
                    Slot::Var
                }
            })
            .collect();
        let has_default = program.body.iter().any(|statement| {
            let Statement::ExportDefaultDeclaration(export) = statement else {
                return false;
            };
            match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                    function.id.is_none()
                }
                ExportDefaultDeclarationKind::ClassDeclaration(class) => class.id.is_none(),
                _ => true,
            }
        });
        let default_slot = has_default.then(|| {
            let anonymous_function = program.body.iter().any(|statement| {
                matches!(statement, Statement::ExportDefaultDeclaration(export)
                    if matches!(&export.declaration,
                        ExportDefaultDeclarationKind::FunctionDeclaration(_)))
            });
            slots.push(match anonymous_function {
                true => Slot::Var,
                false => Slot::Lexical,
            });
            slots.len() as u32 - 1
        });
        slots.push(Slot::Module);

        // The records' entries.
        let mut requests: Vec<Request> = Vec::new();
        let mut request =
            |source: &StringLiteral, with: &Option<oxc_allocator::Box<WithClause>>| {
                let mut attributes: Vec<(String, String)> = with
                    .iter()
                    .flat_map(|with| &with.with_entries)
                    .map(|entry| {
                        let key = match &entry.key {
                            ImportAttributeKey::Identifier(name) => name.name.to_string(),
                            ImportAttributeKey::StringLiteral(text) => {
                                js_text(text.value.encode_utf16())
                            }
                        };
                        (key, js_text(entry.value.value.encode_utf16()))
                    })
                    .collect();
                attributes.sort();
                let request = Request {
                    specifier: js_text(source.value.encode_utf16()),
                    attributes,
                };
                match requests.iter().position(|r| *r == request) {
                    Some(at) => at as u32,
                    None => {
                        requests.push(request);
                        requests.len() as u32 - 1
                    }
                }
            };
        let mut imports = Vec::new();
        // The import of each import binding: its request and the name it imports.
        let mut imported: Vec<(SymbolId, u32, Option<Name>)> = Vec::new();
        let mut locals = Vec::new();
        let mut indirect = Vec::new();
        let mut stars = Vec::new();
        for statement in &program.body {
            match statement {
                Statement::ImportDeclaration(import) => {
                    if import.phase.is_some() {
                        return self.unsupported("an import phase", import.span);
                    }
                    let at = request(&import.source, &import.with_clause);
                    for specifier in import.specifiers.iter().flatten() {
                        let (local, name) = match specifier {
                            ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                                let name = self.rt.name(export_name(&specifier.imported));
                                (&specifier.local, Some(name))
                            }
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
                                (&specifier.local, Some(self.rt.name("default")))
                            }
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                                (&specifier.local, None)
                            }
                        };
                        let symbol = local.symbol_id.get().expect("an import binding");
                        imports.push((at, name.clone(), slot_of(symbol)));
                        imported.push((symbol, at, name));
                    }
                }
                Statement::ExportAllDeclaration(export) => {
                    let at = request(&export.source, &export.with_clause);
                    match &export.exported {
                        Some(name) => {
                            indirect.push((self.rt.name(export_name(name)), at, None));
                        }
                        None => stars.push(at),
                    }
                }
                Statement::ExportFromDeclaration(export) => {
                    let at = request(&export.source, &export.with_clause);
                    for specifier in &export.specifiers {
                        let exported = self.rt.name(export_name(&specifier.exported));
                        let local = self.rt.name(export_name(&specifier.local));
                        indirect.push((exported, at, Some(local)));
                    }
                }
                _ => {}
            }
        }
        for statement in &program.body {
            match statement {
                Statement::ExportNamedDeclaration(export) => {
                    for specifier in &export.specifiers {
                        let exported = self.rt.name(export_name(&specifier.exported));
                        let ModuleExportName::IdentifierReference(local) = &specifier.local else {
                            return self.unsupported("this export", specifier.span);
                        };
                        let reference = local.reference_id.get().expect("a reference");
                        let symbol = self.scoping().get_reference(reference).symbol_id();
                        let Some(symbol) = symbol else {
                            let message = format!("'{}' is not defined", local.name);
                            return Err(crate::front::SyntaxError::new(message, local.span.start));
                        };
                        match imported.iter().find(|(s, ..)| *s == symbol) {
                            // A re-export of an import is the other module's binding, or
                            // its namespace.
                            Some((_, at, name)) => indirect.push((exported, *at, name.clone())),
                            None => locals.push((exported, slot_of(symbol))),
                        }
                    }
                }
                Statement::ExportDeclaration(export) => {
                    let mut bound = Vec::new();
                    match &export.declaration {
                        Declaration::VariableDeclaration(declaration) => {
                            for declarator in &declaration.declarations {
                                bound.extend(declarator.id.get_binding_identifiers());
                            }
                        }
                        Declaration::FunctionDeclaration(function) => bound.extend(&function.id),
                        Declaration::ClassDeclaration(class) => bound.extend(&class.id),
                        _ => return self.unsupported("TypeScript", export.span),
                    }
                    for identifier in bound {
                        let symbol = identifier.symbol_id.get().expect("a binding");
                        locals.push((self.rt.name(identifier.name.as_str()), slot_of(symbol)));
                    }
                }
                Statement::ExportDefaultDeclaration(export) => {
                    let id = match &export.declaration {
                        ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                            function.id.as_ref()
                        }
                        ExportDefaultDeclarationKind::ClassDeclaration(class) => class.id.as_ref(),
                        _ => None,
                    };
                    let slot = match id {
                        Some(id) => slot_of(id.symbol_id.get().expect("a binding")),
                        None => default_slot.expect("a default binding"),
                    };
                    locals.push((self.rt.name("default"), slot));
                }
                _ => {}
            }
        }

        let has_await = {
            let mut found = TopLevelAwait::default();
            found.visit_program(program);
            found.0
        };
        let init = self.module_function(program, &symbols, default_slot, CodeKind::Method, true)?;
        let kind = match has_await {
            true => CodeKind::Async,
            false => CodeKind::Method,
        };
        let body = self.module_function(program, &symbols, default_slot, kind, false)?;
        let info = ModuleInfo {
            slots,
            requests,
            imports,
            locals,
            indirect,
            stars,
            has_await,
            init,
        };
        Ok((body, info))
    }

    /// A function of a module, capturing a variable reference for each of `symbols`, then
    /// the default binding's when it has one, then its own: the one that makes the
    /// function declarations (`init`), or the body.
    fn module_function(
        &mut self,
        program: &Program<'a>,
        symbols: &[SymbolId],
        default_slot: Option<u32>,
        kind: CodeKind,
        init: bool,
    ) -> Compiled<Ref<Code>> {
        let root = self.scoping().root_scope_id();
        self.funcs.push(Func::new(root, true, kind));
        if kind.is_async() {
            self.emit(Op::AsyncStart, &[]);
        }
        let mut index = 0;
        let mut captured = |compiler: &mut Self| {
            let f = compiler.f();
            let register = f.b.late_register();
            f.b.emit_first(Op::GetCapture, &[register, index]);
            index += 1;
            register
        };
        for symbol in symbols {
            let register = captured(self);
            self.locs[symbol.index()] = Some(Loc::Cell(register));
        }
        self.default_cell = default_slot.map(|_| captured(self));
        let module = captured(self);
        self.module_cell = Some(self.hide(module));
        let compiled = match init {
            true => self.module_declarations(program),
            false => self.run(&program.body),
        };
        if compiled.is_ok() {
            let result = self.temp();
            self.emit(Op::LoadUndefined, &[result]);
            self.emit(Op::Return, &[result]);
        }
        let Func { b, .. } = self.funcs.pop().expect("the module's function");
        compiled?;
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
            strict: true,
            kind,
            name,
            source: self.source.clone(),
            span: (program.span.start, program.span.end),
            globals: Globals::default(),
        }))
    }

    /// What a module's environment makes at the link: its function declarations, and the
    /// function of an `export default function` without a name.
    fn module_declarations(&mut self, program: &Program<'a>) -> Compiled {
        self.hoist(&program.body, false)?;
        for statement in &program.body {
            let Statement::ExportDefaultDeclaration(export) = statement else {
                continue;
            };
            let ExportDefaultDeclarationKind::FunctionDeclaration(function) = &export.declaration
            else {
                continue;
            };
            if function.id.is_some() {
                continue;
            }
            let mark = self.f().b.top;
            let object = self.temp();
            let name = utf16("default");
            self.function_object(function, CodeKind::Function, &name, function.span, object)?;
            let cell = self.default_cell.expect("a default binding");
            self.emit(Op::StoreRef, &[cell, object]);
            self.f().b.top = mark;
        }
        Ok(())
    }

    /// The statements of a module that are about its imports and exports.
    pub(super) fn module_statement(&mut self, statement: &Statement<'a>) -> Compiled {
        match statement {
            Statement::ExportDeclaration(export) => match &export.declaration {
                Declaration::VariableDeclaration(declaration) => self.declaration(declaration),
                // Made at the link.
                Declaration::FunctionDeclaration(_) => Ok(()),
                Declaration::ClassDeclaration(class) => {
                    let constructor = self.temp();
                    self.class(class, ClassName::Units(&[]), constructor)
                }
                _ => self.unsupported("TypeScript", export.span),
            },
            Statement::ExportDefaultDeclaration(export) => {
                let name = utf16("default");
                let value = self.temp();
                match &export.declaration {
                    // Made at the link.
                    ExportDefaultDeclarationKind::FunctionDeclaration(_) => return Ok(()),
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        self.class(class, ClassName::Units(&name), value)?;
                        if class.id.is_some() {
                            return Ok(());
                        }
                    }
                    ExportDefaultDeclarationKind::TSInterfaceDeclaration(interface) => {
                        return self.unsupported("TypeScript", interface.span);
                    }
                    other => self.named(other.to_expression(), &name, value)?,
                }
                let cell = self.default_cell.expect("a default binding");
                self.emit(Op::StoreRef, &[cell, value]);
                Ok(())
            }
            // Bound at the link.
            _ => Ok(()),
        }
    }

    /// The register that holds the variable reference of the module that the code being
    /// compiled is in, for `import.meta`.
    pub(super) fn module_register(&mut self) -> Reg {
        let id = self.module_cell.expect("import.meta is module code");
        self.hidden(id)
    }
}
