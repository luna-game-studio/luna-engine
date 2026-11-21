//! Imports and exports, at a module's top level.

use super::*;

impl<'a, 'b> Parser<'a, 'b> {
    /// A ModuleItem.
    pub(super) fn module_item(&mut self) -> Result<Statement<'a>> {
        match self.kind() {
            Kind::Import => {
                let next = self.peek()?;
                match next.kind {
                    Kind::LParen | Kind::Dot => self.statement(),
                    _ => self.import_declaration(),
                }
            }
            Kind::Export => self.export_declaration(),
            _ => self.statement_list_item(),
        }
    }

    fn import_declaration(&mut self) -> Result<Statement<'a>> {
        let start = self.start();
        self.next()?;
        let mut specifiers = None;
        if !self.at(Kind::String) {
            let mut list = self.vec();
            if self.at(Kind::Ident) {
                let local = self.binding_identifier(Declare::Import)?;
                let span = local.span;
                let specifier = self.alloc(ImportDefaultSpecifier { span, local })?;
                self.push(
                    &mut list,
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier),
                )?;
                if self.eat(Kind::Comma)? {
                    self.import_clause_rest(&mut list)?;
                }
            } else {
                self.import_clause_rest(&mut list)?;
            }
            if !self.at_word("from") {
                return self.unexpected();
            }
            self.next()?;
            specifiers = Some(list);
        }
        let source = self.module_specifier()?;
        let with_clause = self.with_clause()?;
        self.semicolon()?;
        let span = self.span_from(start);
        Ok(Statement::ImportDeclaration(self.alloc(
            ImportDeclaration {
                span,
                specifiers,
                source,
                with_clause,
            },
        )?))
    }

    /// `* as ns` or `{ … }` of an import.
    fn import_clause_rest(
        &mut self,
        list: &mut Vec<'a, ImportDeclarationSpecifier<'a>>,
    ) -> Result<()> {
        let start = self.start();
        if self.eat(Kind::Star)? {
            if !self.at_word("as") {
                return self.unexpected();
            }
            self.next()?;
            let local = self.binding_identifier(Declare::Import)?;
            let span = self.span_from(start);
            let specifier = self.alloc(ImportNamespaceSpecifier { span, local })?;
            return self.push(
                list,
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier),
            );
        }
        self.expect(Kind::LBrace)?;
        while !self.at(Kind::RBrace) {
            let specifier_start = self.start();
            let token = self.token();
            let imported = self.module_export_name()?;
            let local = if self.at_word("as") {
                self.next()?;
                self.binding_identifier(Declare::Import)?
            } else {
                match imported {
                    ModuleExportName::IdentifierName(_) if token.kind == Kind::Ident => {
                        self.check_identifier(&token, true)?;
                        self.bind_name(token.name, token.span(), Declare::Import)?
                    }
                    _ => return self.error_at(token.span(), "an import of this name needs 'as'"),
                }
            };
            let span = self.span_from(specifier_start);
            let specifier = self.alloc(ImportSpecifier {
                span,
                imported,
                local,
            })?;
            self.push(list, ImportDeclarationSpecifier::ImportSpecifier(specifier))?;
            if !self.at(Kind::RBrace) {
                self.expect(Kind::Comma)?;
            }
        }
        self.next()
    }

    /// An IdentifierName or a string that is a well-formed name.
    fn module_export_name(&mut self) -> Result<ModuleExportName<'a>> {
        if self.at(Kind::String) {
            let literal = self.string_literal()?;
            if !super::super::lexer::is_well_formed(literal.raw) {
                return self.error_at(
                    literal.span,
                    "a module export name must be well-formed Unicode",
                );
            }
            return Ok(ModuleExportName::StringLiteral(literal));
        }
        Ok(ModuleExportName::IdentifierName(self.identifier_name()?))
    }

    fn module_specifier(&mut self) -> Result<StringLiteral<'a>> {
        self.string_literal()
    }

    /// `with { key: 'value', … }` after a module specifier on the same line.
    fn with_clause(&mut self) -> Result<Option<Box<'a, WithClause<'a>>>> {
        if !self.at(Kind::With) {
            return Ok(None);
        }
        let start = self.start();
        self.next()?;
        self.expect(Kind::LBrace)?;
        let mut with_entries: Vec<'a, ImportAttribute<'a>> = self.vec();
        let mut keys = FxMap::default();
        while !self.at(Kind::RBrace) {
            let entry_start = self.start();
            let key = match self.kind() {
                Kind::String => ImportAttributeKey::StringLiteral(self.string_literal()?),
                _ => ImportAttributeKey::Identifier(self.identifier_name()?),
            };
            // The key's value as code units, which a string's escapes may spell differently.
            let mut units = self.vec();
            let raw = match &key {
                ImportAttributeKey::Identifier(it) => it.name.as_bytes(),
                ImportAttributeKey::StringLiteral(it) => it.raw,
            };
            self.arena.reserve(self.budget, &mut units, raw.len())?;
            match &key {
                ImportAttributeKey::Identifier(it) => units.extend(it.name.encode_utf16()),
                ImportAttributeKey::StringLiteral(it) => {
                    super::super::lexer::cook_string_units(it.raw, &mut |unit| units.push(unit));
                }
            }
            if Self::remember(self.budget, &mut keys, units.into_bump_slice(), ())?.is_some() {
                return self.error_at(key.span(), "duplicate import attribute");
            }
            self.expect(Kind::Colon)?;
            let value = self.string_literal()?;
            let span = self.span_from(entry_start);
            self.push(&mut with_entries, ImportAttribute { span, key, value })?;
            if !self.at(Kind::RBrace) {
                self.expect(Kind::Comma)?;
            }
        }
        self.next()?;
        let span = self.span_from(start);
        Ok(Some(self.alloc(WithClause { span, with_entries })?))
    }

    fn export_declaration(&mut self) -> Result<Statement<'a>> {
        let start = self.start();
        self.next()?;
        let token = self.token();
        match token.kind {
            Kind::Star => {
                self.next()?;
                let exported = match self.at_word("as") {
                    true => {
                        self.next()?;
                        Some(self.module_export_name()?)
                    }
                    false => None,
                };
                if !self.at_word("from") {
                    return self.unexpected();
                }
                self.next()?;
                let source = self.module_specifier()?;
                let with_clause = self.with_clause()?;
                self.semicolon()?;
                let span = self.span_from(start);
                Ok(Statement::ExportAllDeclaration(self.alloc(
                    ExportAllDeclaration {
                        span,
                        exported,
                        source,
                        with_clause,
                    },
                )?))
            }
            Kind::LBrace => {
                self.next()?;
                let mut specifiers = self.vec();
                // Locals that are not identifiers are only allowed with `from`.
                let mut not_local = None;
                while !self.at(Kind::RBrace) {
                    let specifier_start = self.start();
                    let local_token = self.token();
                    let local = self.module_export_name()?;
                    let reserved = local_token.kind != Kind::Ident
                        || super::super::lexer::keyword(local_token.name).is_some();
                    if reserved && not_local.is_none() {
                        not_local = Some(local_token.span());
                    }
                    let exported = match self.at_word("as") {
                        true => {
                            self.next()?;
                            self.module_export_name()?
                        }
                        false => match &local {
                            ModuleExportName::IdentifierName(it) => {
                                ModuleExportName::IdentifierName(IdentifierName {
                                    span: it.span,
                                    name: it.name,
                                })
                            }
                            ModuleExportName::StringLiteral(it) => {
                                ModuleExportName::StringLiteral(StringLiteral {
                                    span: it.span,
                                    raw: it.raw,
                                })
                            }
                            ModuleExportName::IdentifierReference(_) => {
                                unreachable!("not read here")
                            }
                        },
                    };
                    let span = self.span_from(specifier_start);
                    self.push(
                        &mut specifiers,
                        ExportSpecifier {
                            span,
                            local,
                            exported,
                        },
                    )?;
                    if !self.at(Kind::RBrace) {
                        self.expect(Kind::Comma)?;
                    }
                }
                self.next()?;
                if self.at_word("from") {
                    self.next()?;
                    let source = self.module_specifier()?;
                    let with_clause = self.with_clause()?;
                    self.semicolon()?;
                    let span = self.span_from(start);
                    return Ok(Statement::ExportFromDeclaration(self.alloc(
                        ExportFromDeclaration {
                            span,
                            specifiers,
                            source,
                            with_clause,
                        },
                    )?));
                }
                if let Some(span) = not_local {
                    return self.error_at(span, "an exported binding must be an identifier");
                }
                // The locals refer to the module's bindings.
                let mut referred = self.vec();
                for specifier in specifiers {
                    let ExportSpecifier {
                        span,
                        local,
                        exported,
                    } = specifier;
                    let ModuleExportName::IdentifierName(name) = local else {
                        unreachable!("checked above")
                    };
                    let token = Token {
                        name: name.name,
                        start: name.span.start,
                        end: name.span.end,
                        ..self.token()
                    };
                    self.check_identifier(&token, false)?;
                    let reference = self.reference(name.name, name.span, ReferenceFlags::Read)?;
                    let local = ModuleExportName::IdentifierReference(reference);
                    self.push(
                        &mut referred,
                        ExportSpecifier {
                            span,
                            local,
                            exported,
                        },
                    )?;
                }
                self.semicolon()?;
                let span = self.span_from(start);
                Ok(Statement::ExportNamedDeclaration(self.alloc(
                    ExportNamedDeclaration {
                        span,
                        specifiers: referred,
                    },
                )?))
            }
            Kind::Default => {
                self.next()?;
                let token = self.token();
                let declaration = match token.kind {
                    Kind::Function => {
                        self.anonymous_default = true;
                        let function =
                            self.function(token.start, FunctionType::FunctionDeclaration, false);
                        self.anonymous_default = false;
                        ExportDefaultDeclarationKind::FunctionDeclaration(function?)
                    }
                    Kind::Class => {
                        self.anonymous_default = true;
                        let class = self.class(ClassType::ClassDeclaration);
                        self.anonymous_default = false;
                        ExportDefaultDeclarationKind::ClassDeclaration(class?)
                    }
                    Kind::Ident
                        if token.name == "async" && !token.escaped && {
                            let next = self.peek()?;
                            next.kind == Kind::Function && !next.newline_before
                        } =>
                    {
                        self.next()?;
                        self.anonymous_default = true;
                        let function =
                            self.function(token.start, FunctionType::FunctionDeclaration, true);
                        self.anonymous_default = false;
                        ExportDefaultDeclarationKind::FunctionDeclaration(function?)
                    }
                    _ => {
                        let expression = self.assign(false)?;
                        self.semicolon()?;
                        ExportDefaultDeclarationKind::Expression(expression)
                    }
                };
                let span = self.span_from(start);
                Ok(Statement::ExportDefaultDeclaration(
                    self.alloc(ExportDefaultDeclaration { span, declaration })?,
                ))
            }
            _ => {
                let statement = match token.kind {
                    Kind::Var | Kind::Const | Kind::Function | Kind::Class => {
                        self.statement_list_item()?
                    }
                    Kind::Ident if self.at_word("let") || self.at_word("async") => {
                        let statement = self.statement_list_item()?;
                        if !matches!(
                            statement,
                            Statement::VariableDeclaration(_) | Statement::FunctionDeclaration(_)
                        ) {
                            return self.error_at(token.span(), "unexpected token after export");
                        }
                        statement
                    }
                    _ => return self.unexpected(),
                };
                let declaration = match statement {
                    Statement::VariableDeclaration(it) => Declaration::VariableDeclaration(it),
                    Statement::FunctionDeclaration(it) => Declaration::FunctionDeclaration(it),
                    Statement::ClassDeclaration(it) => Declaration::ClassDeclaration(it),
                    _ => return self.error_at(token.span(), "unexpected token after export"),
                };
                let span = self.span_from(start);
                Ok(Statement::ExportDeclaration(
                    self.alloc(ExportDeclaration { span, declaration })?,
                ))
            }
        }
    }

    /// A module's exports: each name exported once, and each local export a binding the
    /// module declares.
    pub(super) fn check_exports(&mut self, body: &[Statement<'a>]) -> Result<()> {
        let mut exported = FxMap::default();
        let root = self.scopes.analysis.root_scope_id();
        for statement in body {
            match statement {
                Statement::ExportNamedDeclaration(export) => {
                    for specifier in &export.specifiers {
                        if let ModuleExportName::IdentifierReference(local) = &specifier.local
                            && self.scopes.analysis.get_binding(root, local.name).is_none()
                        {
                            let message =
                                format!("export '{}' is not defined", shorten(local.name));
                            return self.error_at(local.span, message);
                        }
                        self.export_name(&mut exported, &specifier.exported)?;
                    }
                }
                Statement::ExportFromDeclaration(export) => {
                    for specifier in &export.specifiers {
                        self.export_name(&mut exported, &specifier.exported)?;
                    }
                }
                Statement::ExportAllDeclaration(export) => {
                    if let Some(name) = &export.exported {
                        self.export_name(&mut exported, name)?;
                    }
                }
                Statement::ExportDefaultDeclaration(export) => {
                    let name = IdentifierName {
                        span: export.span,
                        name: "default",
                    };
                    self.export_name(&mut exported, &ModuleExportName::IdentifierName(name))?;
                }
                Statement::ExportDeclaration(export) => {
                    let each =
                        |name: &mut dyn FnMut(&BindingIdentifier<'a>)| match &export.declaration {
                            Declaration::VariableDeclaration(declaration) => {
                                for declarator in &declaration.declarations {
                                    declarator.id.bound_names(&mut &mut *name);
                                }
                            }
                            Declaration::FunctionDeclaration(function) => {
                                function.id.iter().for_each(name)
                            }
                            Declaration::ClassDeclaration(class) => class.id.iter().for_each(name),
                        };
                    let mut count = 0;
                    each(&mut |_| count += 1);
                    let mut names = self.vec();
                    self.arena.reserve(self.budget, &mut names, count)?;
                    each(&mut |identifier| {
                        let name = IdentifierName {
                            span: identifier.span,
                            name: identifier.name,
                        };
                        names.push(ModuleExportName::IdentifierName(name));
                    });
                    for name in &names {
                        self.export_name(&mut exported, name)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Records the exported `name`, failing when the module exports it already.
    fn export_name(
        &mut self,
        exported: &mut FxMap<&'a [u16], ()>,
        name: &ModuleExportName<'a>,
    ) -> Result<()> {
        let (raw, string) = match name {
            ModuleExportName::IdentifierName(it) => (it.name.as_bytes(), false),
            ModuleExportName::IdentifierReference(it) => (it.name.as_bytes(), false),
            ModuleExportName::StringLiteral(it) => (it.raw, true),
        };
        let mut units = self.vec();
        self.arena.reserve(self.budget, &mut units, raw.len())?;
        match string {
            true => super::super::lexer::cook_string_units(raw, &mut |unit| units.push(unit)),
            false => units.extend(name.name().encode_utf16()),
        }
        if Self::remember(self.budget, exported, units.into_bump_slice(), ())?.is_some() {
            let message = format!("duplicate exported name '{}'", shorten(&name.name()));
            return self.error_at(name.span(), message);
        }
        Ok(())
    }
}
