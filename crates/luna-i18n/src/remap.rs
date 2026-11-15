//! `[assets]` of a string table: the assets a language shows in place of others (a title
//! picture with baked text). The active language's pairs are written for `luna.assets`, which
//! loads each such asset with the other's payload into its own entity.

use luna_data::{Pos, Table};
use luna_ecs::Registry;
use luna_scene::{ASSETS, NamedAsset, REMAPS_BLOB, importer_name, named_asset};

use crate::table::{File, located};

/// One pair of `[assets]`: the reference to an asset, and to the asset shown instead.
#[derive(Clone, Debug)]
pub(crate) struct Remap {
    pub from: String,
    pub to: String,
    /// The pair's key.
    pub at: Pos,
}

/// The pairs of the `[assets]` table of a table file's `root`; a value that is no string is
/// left out with a problem at its key.
pub(crate) fn read(path: &str, root: &Table, problems: &mut Vec<String>) -> Vec<Remap> {
    let Some(assets) = root.get("assets") else {
        return Vec::new();
    };
    let Some(table) = assets.as_table() else {
        problems.push(located(
            path,
            assets.at,
            "[assets] is a table of asset references",
        ));
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, item) in table.iter() {
        match item.as_str() {
            Some(to) => out.push(Remap {
                from: key.name.clone(),
                to: to.to_string(),
                at: key.at,
            }),
            None => problems.push(located(
                path,
                key.at,
                format!("{} takes the asset shown instead: \"@path#id\"", key.name),
            )),
        }
    }
    out
}

/// Writes the remaps of `chain`'s languages, the active one's first and English's never,
/// resolved to ids through the project's index, as blob [`REMAPS_BLOB`] on the `luna.assets`
/// singleton: 16-byte records sorted by the first id. A pair naming no asset is left out, and
/// the first pair for an asset wins.
pub(crate) fn write<'a>(
    registry: &mut Registry,
    files: impl Iterator<Item = &'a File> + Clone,
    chain: &[String],
) {
    let mut pairs: Vec<(u64, u64)> = Vec::new();
    for language in chain.iter().filter(|l| *l != "en") {
        for file in files.clone().filter(|f| f.language == *language) {
            for r in &file.assets {
                let named = |s: &str| named_asset(registry, s).ok().map(|n| n.id);
                let (Some(from), Some(to)) = (named(&r.from), named(&r.to)) else {
                    continue;
                };
                if !pairs.iter().any(|p| p.0 == from) {
                    pairs.push((from, to));
                }
            }
        }
    }
    pairs.sort();
    let bytes: Vec<u8> = (pairs.iter())
        .flat_map(|(a, b)| a.to_le_bytes().into_iter().chain(b.to_le_bytes()))
        .collect();
    let now = luna_app::state_blob(registry, ASSETS, REMAPS_BLOB);
    if now.unwrap_or_default() != bytes {
        luna_app::set_state_blob(registry, ASSETS, REMAPS_BLOB, bytes);
    }
}

/// The problem of a pair in an English table.
pub(crate) fn english(path: &str, r: &Remap) -> String {
    let why = format!(
        "English shows its own assets; remap {} in a translation",
        r.from
    );
    located(path, r.at, why)
}

/// The problems of the `[assets]` of `files` against the project of `registry`: a pair in
/// English, a reference that names no asset, an asset that is no import, and two imports by
/// different importers.
pub(crate) fn check<'a>(registry: &Registry, files: impl Iterator<Item = &'a File>) -> Vec<String> {
    let mut out = Vec::new();
    for file in files {
        for r in &file.assets {
            if file.language == "en" {
                out.push(english(&file.path, r));
                continue;
            }
            let problem = |why: String| located(&file.path, r.at, why);
            let (from, to) = match (named_asset(registry, &r.from), named_asset(registry, &r.to)) {
                (Ok(from), Ok(to)) => (from, to),
                (Err(why), _) | (_, Err(why)) => {
                    out.push(problem(why));
                    continue;
                }
            };
            if let Some(n) = [&to, &from].into_iter().find(|n| n.kind != "import") {
                out.push(problem(format!(
                    "{} is no import but a {}; [assets] shows one import in place of another",
                    n.path, n.kind
                )));
                continue;
            }
            let importer = |n: &NamedAsset| importer_name(registry, &n.path);
            if let (Some(a), Some(b)) = (importer(&from), importer(&to))
                && a != b
            {
                out.push(problem(format!(
                    "{} is imported by {b}, {} by {a}",
                    to.path, from.path
                )));
            }
        }
    }
    out
}
