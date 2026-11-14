//! The `luna.ui_import` module: the `luna.assets` importer of font files, so rich text names
//! fonts by asset path. An imported font is a font entity (`UiFont` and its `font_data`), and
//! importing it again reloads its face.

use luna_abi::status;
use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_scene::{Import, ImporterName, SOURCE_BLOB, importer_api};

use crate::UI;
use crate::text::{FONT_DATA_BLOB, UiFont};

/// Name of the UI import module.
pub const UI_IMPORT: &str = "luna.ui_import";
/// The font importer's table.
pub const FONT_IMPORTER: &str = "luna.ui_import.font.v2";
/// Raising it makes the fonts it imported import again.
pub const FONT_IMPORTER_VERSION: u32 = 1;

/// The `luna.ui_import` static module.
pub struct UiImportModule;

#[cfg(feature = "module")]
impl Module for UiImportModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(UI_IMPORT, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-ui/docs/ui_import")
            // `luna.ui` owns the font component and blob the importer writes.
            .requires(UI, "*")
            .provides_api(FONT_IMPORTER, 0)
            .uses_api(importer_api::NAME, 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![(
            "crates/luna-ui/docs/ui_import/ui_import.luna",
            include_str!("../docs/ui_import/ui_import.luna"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide_api(
            include_str!("../api/luna.ui_import.font.v2.luna"),
            import_font,
        )?;
        let importers = ctx.api(importer_api::NAME)?;
        let registry = ctx.registry();
        for extension in ["ttf", "otf", "ttc", "otc", "woff", "woff2"] {
            let name = ImporterName {
                extension: registry.intern(extension).0,
                importer: registry.intern(FONT_IMPORTER).0,
                version: FONT_IMPORTER_VERSION,
                settings: u32::MAX,
            };
            importer_api::register(&importers, &mut *registry, &name).map_err(|s| {
                ModuleError::Failed(format!("registering the `.{extension}` importer: {s}"))
            })?;
        }
        Ok(())
    }
}

fn import_font(call: &mut ApiCall) -> i32 {
    let Ok(Import {
        asset: Some(asset),
        source: Some(source),
        ..
    }) = call.input::<Import>()
    else {
        return status::INVALID;
    };
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let blob = w.register_blob(SOURCE_BLOB);
    let Some(bytes) = w.blob(source, blob).map(<[u8]>::to_vec) else {
        return status::NOT_FOUND;
    };
    if luna_text::FontDb::new().load(bytes.clone()).is_err() {
        return status::INVALID;
    }
    if w.get::<UiFont>(asset).is_none() {
        w.insert(asset, (UiFont::default(),));
    }
    let data = w.register_blob(FONT_DATA_BLOB);
    w.set_blob(asset, data, bytes);
    status::OK
}
