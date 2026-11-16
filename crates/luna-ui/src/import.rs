//! The `luna.ui_import` module: the `luna.assets` importer of font files, so rich text names
//! fonts by asset path, and the entity-file codec of `text_args`, so a file writes a binding's
//! arguments as a table. An imported font is a font entity (`UiFont` and its `font_data`), and
//! importing it again reloads its face. A cook that hands the importer characters to keep gets
//! the font cut to them.

use luna_abi::status;
use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::BlobId;
use luna_scene::{
    BlobRef, CodecName, DECODE, Import, ImporterName, SOURCE_BLOB, VALUE_BLOB, codec_api,
    importer_api,
};

use crate::UI;
use crate::text::{FONT_DATA_BLOB, TEXT_ARGS_BLOB, UiFont};

/// Name of the UI import module.
pub const UI_IMPORT: &str = "luna.ui_import";
/// The font importer's table.
pub const FONT_IMPORTER: &str = "luna.ui_import.font.v2";
/// Raising it makes the fonts it imported import again.
pub const FONT_IMPORTER_VERSION: u32 = 1;
/// The entity-file codec's table, of the `text_args` blob.
pub const UI_CODEC: &str = "luna.ui_import.codec.v3";

/// The `luna.ui_import` static module.
pub struct UiImportModule;

#[cfg(feature = "module")]
luna_app::api! {
    pub(crate) mod ui_codec_api = "luna.ui_import.codec.v3", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, NOT_FOUND)]
            fn decode(luna_scene::BlobRef) -> luna_scene::Empty;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn encode(luna_scene::BlobRef) -> luna_scene::Empty;
    }
}

#[cfg(feature = "module")]
luna_app::api! {
    pub(crate) mod font_api = "luna.ui_import.font.v2", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID)]
            fn import(luna_scene::Import) -> luna_scene::Empty;
    }
}

#[cfg(feature = "module")]
impl Module for UiImportModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(UI_IMPORT, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-ui/docs/ui_import")
            // `luna.ui` owns the font component and blob the importer writes.
            .requires(UI, "*")
            .provides_api(FONT_IMPORTER, 0)
            .provides_api(UI_CODEC, 0)
            .uses_api(importer_api::NAME, 0)
            .uses_api(codec_api::NAME, 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-ui/docs/ui_import")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide(font_api::table(), import_font)?;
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
        ctx.provide(ui_codec_api::table(), codec)?;
        let codecs = ctx.api(codec_api::NAME)?;
        let registry = ctx.registry();
        let name = CodecName {
            blob: registry.intern(TEXT_ARGS_BLOB).0,
            codec: registry.intern(UI_CODEC).0,
        };
        codec_api::register(&codecs, &mut *registry, &name).map_err(|s| {
            ModuleError::Failed(format!("registering the codec of {TEXT_ARGS_BLOB}: {s}"))
        })?;
        Ok(())
    }
}

/// `text_args` in entity files: the JSON object it holds, read and written as a value.
fn codec(call: &mut ApiCall) -> i32 {
    let entry = call.entry;
    let (
        Ok(BlobRef {
            entity: Some(e),
            blob,
        }),
        Some(w),
    ) = (call.input::<BlobRef>(), call.registry.write())
    else {
        return status::INVALID;
    };
    let (blob, value) = (BlobId(blob), w.register_blob(VALUE_BLOB));
    if w.blob_name(blob) != Some(TEXT_ARGS_BLOB) {
        return status::NOT_FOUND;
    }
    let object = |bytes: &[u8]| {
        let v = serde_json::from_slice::<serde_json::Value>(bytes).ok()?;
        v.is_object().then(|| v.to_string().into_bytes())
    };
    let (from, to) = if entry == DECODE {
        (value, blob)
    } else {
        (blob, value)
    };
    match object(w.blob(e, from).unwrap_or_default()) {
        Some(json) => {
            w.set_blob(e, to, json);
            status::OK
        }
        None if entry == DECODE => status::INVALID,
        None => status::OK,
    }
}

fn import_font(call: &mut ApiCall) -> i32 {
    let Ok(Import {
        asset: Some(asset),
        source: Some(source),
        settings,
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
    let Ok(faces) = luna_text::FontDb::new().load(bytes.clone()) else {
        return status::INVALID;
    };
    // The browser cooks nothing, so nothing hands it characters to keep.
    #[cfg(target_arch = "wasm32")]
    let _ = (settings, faces);
    #[cfg(not(target_arch = "wasm32"))]
    let bytes = {
        let keep = w.blob_id(luna_scene::KEEP_CHARS_BLOB);
        let keep = (keep.zip(settings))
            .and_then(|(blob, settings)| w.blob(settings, blob))
            .map(|chars| String::from_utf8_lossy(chars).into_owned());
        // A cut holds one face, so a collection would lose the others a font entity can name.
        let cut = keep.map(|chars| match faces.len() {
            1 => luna_text::cut(&bytes, 0, &chars).map_err(|e| e.to_string()),
            n => Err(format!(
                "a collection of {n} faces cannot be cut, which would keep one of them; keep \
                 it whole (full = true)"
            )),
        });
        match cut {
            None => bytes,
            Some(Ok(cut)) => {
                let lacking = w.register_blob(luna_scene::LACKING_CHARS_BLOB);
                w.set_blob(asset, lacking, cut.lacking.into_bytes());
                cut.data
            }
            Some(Err(e)) => {
                let why = w.register_blob(luna_scene::IMPORT_ERROR_BLOB);
                w.set_blob(asset, why, e.into_bytes());
                return status::INVALID;
            }
        }
    };
    if w.get::<UiFont>(asset).is_none() {
        w.insert(asset, (UiFont::default(),));
    }
    let data = w.register_blob(FONT_DATA_BLOB);
    w.set_blob(asset, data, bytes);
    status::OK
}
