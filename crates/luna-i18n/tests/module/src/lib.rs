//! A static module whose string tables its build script embeds as JSON.

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest, StringsFile};

/// The module `test.i18n`, whose ids start with `test.i18n.`.
pub struct TablesModule;

impl Module for TablesModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.i18n", "1.0.0")
    }

    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }

    fn strings(&self) -> Vec<StringsFile> {
        luna_i18n::strings!("crates/luna-i18n/tests/module": "strings/en.strings.toml", "strings/zh-CN.strings.toml")
    }
}
