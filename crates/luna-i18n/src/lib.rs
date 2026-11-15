//! The `luna.i18n` module: a game's text in every language it ships. String tables
//! (`strings/<lang>.strings.toml`, JSON in packs) come from modules and the project; the
//! language is BCP 47, chosen from the player's and resolved through CLDR's fallback chain and
//! likely subtags (`zh` and `zh-SG` reach `zh-CN`) to English; a message is text with `{name}`
//! placeholders or CLDR plural forms chosen on `count`, with numbers formatted for the language
//! and right-to-left text isolated. `en-XA` is built in: English accented, lengthened and
//! bracketed.
//!
//! - **Data**: [`I18nSettings`] (the requested language) and [`I18nState`] (the active one) on
//!   the `luna.i18n` singleton, the channel [`LanguageChanged`], the blobs [`LANGUAGES_BLOB`]
//!   (the listed languages) and [`FONTS_BLOB`].
//! - **Rust**: [`text`], [`args!`], [`msg`], [`Text`] and [`resolve`], [`language`],
//!   [`languages`], [`set_language`], [`set_languages`], [`set_fonts`] and [`font_key`],
//!   [`is_rtl`], [`drawn_characters`]; [`strings!`] embeds a static module's tables.
//! - **Agents**: the capabilities `i18n.check` (also over the keys other modules bind, given by
//!   [`check_bound_keys`]), `i18n.missing.list` and `i18n.language.set`.

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

mod caps;
mod format;
mod message;
mod module;
mod pseudo;
mod remap;
mod table;
pub mod testing;

pub use caps::{BoundKeys, check_bound_keys};
pub use format::{drawn_characters, is_rtl};
pub use luna_app::StringsFile;
pub use luna_app::lang::LangError;
pub use message::{Arg, Args, Message, Text, msg};
pub use module::{
    FONTS_BLOB, FontKey, I18N, I18nModule, I18nSettings, I18nState, LANGUAGES_BLOB,
    LanguageChanged, REQUEST_BLOB, SWITCH, WATCH, font_key, language, languages, reached,
    request_language, resolve, set_fonts, set_language, set_languages, text,
};

/// [`Args`] from `name: value` pairs, each value an integer, a float, a string or a [`Message`]:
/// `args! { count: 3, title: msg("demo.layout.physics") }`.
#[macro_export]
macro_rules! args {
    ($($name:ident : $value:expr),* $(,)?) => {
        $crate::Args::from(vec![$((stringify!($name).to_string(), $crate::Arg::from($value))),*])
    };
}

/// A static module's string tables, embedded as the JSON its build script wrote with
/// `luna_data::build::json` for each path: `strings!("crates/luna-ui": "strings/en.strings.toml",
/// "strings/zh-CN.strings.toml")` in its `Module::strings`. The first literal is the module's
/// directory from the root of its repository, so each table is named by the path an agent edits.
#[macro_export]
macro_rules! strings {
    ($dir:literal : $($path:literal),* $(,)?) => {
        vec![$($crate::StringsFile::Embedded(
            concat!($dir, "/", $path),
            include_str!(concat!(env!("OUT_DIR"), "/", $path, ".json")),
        )),*]
    };
}
