//! A module's record, as ECMA-262's Source Text Module Record has it: the modules it
//! requests with their attributes, its import entries, and its local, indirect and star
//! export entries.

use super::arena::{Arena, Budget, Exhausted, Vec};
use super::ast::*;
use super::lexer::cook_string_units;
use super::scope::{FxMap, SymbolId, insert};

/// A module the module requests: its specifier and its import attributes, each as code
/// units, since a specifier may hold a lone surrogate.
#[derive(Debug, PartialEq, Eq)]
pub struct ModuleRequest<'a> {
    pub specifier: &'a [u16],
    /// The attributes as written: each key and value.
    pub attributes: Vec<'a, (&'a [u16], &'a [u16])>,
    /// Where the specifier is, at its first request.
    pub span: Span,
}

/// A name a module imports or exports, cooked: a string name is well-formed Unicode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name<'a> {
    pub name: &'a str,
    pub span: Span,
}

/// What an import entry imports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportName<'a> {
    Name(Name<'a>),
    /// `* as ns`.
    Namespace,
}

/// `import … from …`: one binding of the module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportEntry<'a> {
    /// The index of the request in [`ModuleRecord::requests`].
    pub request: usize,
    pub import_name: ImportName<'a>,
    pub local_name: Name<'a>,
    pub symbol: Option<SymbolId>,
}

/// What an export entry of another module exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportImportName<'a> {
    Name(Name<'a>),
    /// `export * as ns from`.
    All,
    /// `export * from`.
    AllButDefault,
}

/// One export, as ECMA-262's ExportEntry Record: a local export has a local name, an
/// indirect one a request and an import name, a star one a request alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportEntry<'a> {
    pub export_name: Option<Name<'a>>,
    pub request: Option<usize>,
    pub import_name: Option<ExportImportName<'a>>,
    /// The local binding; `*default*` for `export default` of an expression or of an
    /// anonymous function or class.
    pub local_name: Option<Name<'a>>,
}

/// A module's requests and entries.
#[derive(Debug)]
pub struct ModuleRecord<'a> {
    /// The requests in source order, each once (the same specifier with the same
    /// attributes is one request).
    pub requests: Vec<'a, ModuleRequest<'a>>,
    pub imports: Vec<'a, ImportEntry<'a>>,
    pub local_exports: Vec<'a, ExportEntry<'a>>,
    pub indirect_exports: Vec<'a, ExportEntry<'a>>,
    pub star_exports: Vec<'a, ExportEntry<'a>>,
}

impl<'a> ModuleRecord<'a> {
    /// The record of `program`, a module, in `arena`.
    pub fn new(
        arena: &'a Arena,
        budget: &mut dyn Budget,
        program: &Program<'a>,
    ) -> Result<ModuleRecord<'a>, Exhausted> {
        let mut builder = RecordBuilder {
            arena,
            budget,
            record: ModuleRecord {
                requests: arena.vec(),
                imports: arena.vec(),
                local_exports: arena.vec(),
                indirect_exports: arena.vec(),
                star_exports: arena.vec(),
            },
            exports: arena.vec(),
            requested: FxMap::default(),
        };
        for statement in &program.body {
            builder.statement(statement)?;
        }
        builder.finish()
    }
}

struct RecordBuilder<'a, 'b> {
    arena: &'a Arena,
    budget: &'b mut dyn Budget,
    record: ModuleRecord<'a>,
    /// The export entries as written, before imports re-exported become indirect.
    exports: Vec<'a, ExportEntry<'a>>,
    /// Each request's index by its specifier and its attributes sorted.
    requested: FxMap<(&'a [u16], Attributes<'a>), usize>,
}

/// A request's attributes, each key with its value.
type Attributes<'a> = &'a [(&'a [u16], &'a [u16])];

impl<'a> RecordBuilder<'a, '_> {
    fn statement(&mut self, statement: &Statement<'a>) -> Result<(), Exhausted> {
        match statement {
            Statement::ImportDeclaration(import) => {
                let request = self.request(&import.source, import.with_clause.as_deref())?;
                for specifier in import.specifiers.iter().flatten() {
                    let (import_name, local) = match specifier {
                        ImportDeclarationSpecifier::ImportSpecifier(it) => {
                            (ImportName::Name(self.name(&it.imported)?), &it.local)
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(it) => {
                            let name = Name {
                                name: "default",
                                span: it.local.span,
                            };
                            (ImportName::Name(name), &it.local)
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(it) => {
                            (ImportName::Namespace, &it.local)
                        }
                    };
                    let entry = ImportEntry {
                        request,
                        import_name,
                        local_name: binding(local),
                        symbol: local.symbol_id.get(),
                    };
                    self.arena
                        .push(self.budget, &mut self.record.imports, entry)?;
                }
            }
            Statement::ExportNamedDeclaration(export) => {
                for specifier in &export.specifiers {
                    let entry = ExportEntry {
                        export_name: Some(self.name(&specifier.exported)?),
                        request: None,
                        import_name: None,
                        local_name: Some(self.name(&specifier.local)?),
                    };
                    self.arena.push(self.budget, &mut self.exports, entry)?;
                }
            }
            Statement::ExportFromDeclaration(export) => {
                let request = self.request(&export.source, export.with_clause.as_deref())?;
                for specifier in &export.specifiers {
                    let entry = ExportEntry {
                        export_name: Some(self.name(&specifier.exported)?),
                        request: Some(request),
                        import_name: Some(ExportImportName::Name(self.name(&specifier.local)?)),
                        local_name: None,
                    };
                    self.arena.push(self.budget, &mut self.exports, entry)?;
                }
            }
            Statement::ExportAllDeclaration(export) => {
                let request = self.request(&export.source, export.with_clause.as_deref())?;
                let (export_name, import_name) = match &export.exported {
                    Some(name) => (Some(self.name(name)?), ExportImportName::All),
                    None => (None, ExportImportName::AllButDefault),
                };
                let entry = ExportEntry {
                    export_name,
                    request: Some(request),
                    import_name: Some(import_name),
                    local_name: None,
                };
                self.arena.push(self.budget, &mut self.exports, entry)?;
            }
            Statement::ExportDefaultDeclaration(export) => {
                let id = match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        function.id.as_ref()
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => class.id.as_ref(),
                    ExportDefaultDeclarationKind::Expression(_) => None,
                };
                let local = match id {
                    Some(id) => binding(id),
                    None => Name {
                        name: "*default*",
                        span: export.span,
                    },
                };
                let entry = ExportEntry {
                    export_name: Some(Name {
                        name: "default",
                        span: export.span,
                    }),
                    request: None,
                    import_name: None,
                    local_name: Some(local),
                };
                self.arena.push(self.budget, &mut self.exports, entry)?;
            }
            Statement::ExportDeclaration(export) => {
                let mut names = self.arena.vec();
                let each = |name: &mut dyn FnMut(&BindingIdentifier<'a>)| match &export.declaration
                {
                    Declaration::VariableDeclaration(declaration) => {
                        for declarator in &declaration.declarations {
                            declarator.id.bound_names(&mut &mut *name);
                        }
                    }
                    Declaration::FunctionDeclaration(function) => function.id.iter().for_each(name),
                    Declaration::ClassDeclaration(class) => class.id.iter().for_each(name),
                };
                let mut count = 0;
                each(&mut |_| count += 1);
                self.arena.reserve(self.budget, &mut names, count)?;
                each(&mut |identifier| names.push(binding(identifier)));
                for name in names {
                    let entry = ExportEntry {
                        export_name: Some(name),
                        request: None,
                        import_name: None,
                        local_name: Some(name),
                    };
                    self.arena.push(self.budget, &mut self.exports, entry)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// ECMA-262's ParseModule: a local export of an imported binding becomes an indirect
    /// export of what it imports, a namespace's as `export * as`.
    fn finish(mut self) -> Result<ModuleRecord<'a>, Exhausted> {
        let exports = std::mem::replace(&mut self.exports, self.arena.vec());
        let mut imported = FxMap::default();
        for (index, import) in self.record.imports.iter().enumerate() {
            insert(self.budget, &mut imported, import.local_name.name, index)?;
        }
        for entry in exports {
            let target = match (entry.request, entry.local_name) {
                (None, Some(local)) => {
                    let import = imported
                        .get(local.name)
                        .map(|index| self.record.imports[*index]);
                    match import {
                        Some(ImportEntry {
                            request,
                            import_name,
                            ..
                        }) => {
                            let import_name = match import_name {
                                ImportName::Name(name) => ExportImportName::Name(name),
                                ImportName::Namespace => ExportImportName::All,
                            };
                            let indirect = ExportEntry {
                                export_name: entry.export_name,
                                request: Some(request),
                                import_name: Some(import_name),
                                local_name: None,
                            };
                            self.arena.push(
                                self.budget,
                                &mut self.record.indirect_exports,
                                indirect,
                            )?;
                            continue;
                        }
                        _ => &mut self.record.local_exports,
                    }
                }
                _ if entry.import_name == Some(ExportImportName::AllButDefault) => {
                    &mut self.record.star_exports
                }
                _ => &mut self.record.indirect_exports,
            };
            self.arena.push(self.budget, target, entry)?;
        }
        Ok(self.record)
    }

    /// The index of the request of `source` with `with`, made the first time.
    fn request(
        &mut self,
        source: &StringLiteral<'a>,
        with: Option<&WithClause<'a>>,
    ) -> Result<usize, Exhausted> {
        let specifier = self.units(source.raw)?;
        let mut attributes = self.arena.vec();
        for attribute in with.iter().flat_map(|with| with.with_entries.iter()) {
            let key = match &attribute.key {
                ImportAttributeKey::Identifier(it) => {
                    let mut units = self.arena.vec();
                    self.arena.reserve(self.budget, &mut units, it.name.len())?;
                    units.extend(it.name.encode_utf16());
                    units.into_bump_slice()
                }
                ImportAttributeKey::StringLiteral(it) => self.units(it.raw)?,
            };
            let value = self.units(attribute.value.raw)?;
            self.arena
                .push(self.budget, &mut attributes, (key, value))?;
        }
        // ECMA-262's ModuleRequestsEqual: the same specifier and the same attributes, in
        // any order.
        let mut sorted = self.arena.vec();
        self.arena
            .reserve(self.budget, &mut sorted, attributes.len())?;
        sorted.extend(attributes.iter().copied());
        sorted.sort_unstable();
        let key = (specifier, sorted.into_bump_slice());
        let index = self.record.requests.len();
        if let Some(first) = insert(self.budget, &mut self.requested, key, index)? {
            self.requested.insert(key, first);
            return Ok(first);
        }
        let request = ModuleRequest {
            specifier,
            attributes,
            span: source.span,
        };
        self.arena
            .push(self.budget, &mut self.record.requests, request)?;
        Ok(index)
    }

    /// The code units of a string whose text between the quotes is `raw`.
    fn units(&mut self, raw: &[u8]) -> Result<&'a [u16], Exhausted> {
        let mut units = self.arena.vec();
        self.arena.reserve(self.budget, &mut units, raw.len())?;
        cook_string_units(raw, &mut |unit| units.push(unit));
        Ok(units.into_bump_slice())
    }

    /// An export or import name, cooked.
    fn name(&mut self, name: &ModuleExportName<'a>) -> Result<Name<'a>, Exhausted> {
        let span = name.span();
        let name = match name {
            ModuleExportName::IdentifierName(it) => it.name,
            ModuleExportName::IdentifierReference(it) => it.name,
            ModuleExportName::StringLiteral(it) => {
                let units = self.units(it.raw)?;
                let mut text = self.arena.vec();
                self.arena.reserve(self.budget, &mut text, it.raw.len())?;
                for char in char::decode_utf16(units.iter().copied()) {
                    let char = char.unwrap_or(char::REPLACEMENT_CHARACTER);
                    text.extend_from_slice(char.encode_utf8(&mut [0; 4]).as_bytes());
                }
                let text = bumpalo::collections::String::from_utf8(text);
                text.expect("a name's characters").into_bump_str()
            }
        };
        Ok(Name { name, span })
    }
}

fn binding<'a>(identifier: &BindingIdentifier<'a>) -> Name<'a> {
    Name {
        name: identifier.name,
        span: identifier.span,
    }
}
