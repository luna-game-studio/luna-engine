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

/// A pair resolved, or why it is refused.
type Resolved<'a> = (
    &'a File,
    &'a Remap,
    Result<(NamedAsset, NamedAsset), String>,
);

/// What `r` names, or why the pair is refused: a reference that names no asset, an asset that
/// is no import, two imports by different importers.
fn pair(registry: &Registry, r: &Remap) -> Result<(NamedAsset, NamedAsset), String> {
    let from = named_asset(registry, &r.from)?;
    let to = named_asset(registry, &r.to)?;
    if let Some(n) = [&to, &from].into_iter().find(|n| n.kind != "import") {
        return Err(format!(
            "{} is no import but a {}; [assets] shows one import in place of another",
            n.path, n.kind
        ));
    }
    let importer = |n: &NamedAsset| importer_name(registry, &n.path);
    if let (Some(a), Some(b)) = (importer(&from), importer(&to))
        && a != b
    {
        return Err(format!(
            "{} is imported by {b}, {} by {a}",
            to.path, from.path
        ));
    }
    Ok((from, to))
}

/// The pairs of one language's `files`, each resolved or refused; a pair whose target the
/// language remaps too is refused, since a remapped asset shows its target's own payload.
fn resolved<'a>(registry: &Registry, files: &[&'a File]) -> Vec<Resolved<'a>> {
    let mut out: Vec<Resolved> = (files.iter())
        .flat_map(|f| f.assets.iter().map(move |r| (*f, r)))
        .map(|(f, r)| (f, r, pair(registry, r)))
        .collect();
    let froms: Vec<(u64, String)> = (out.iter())
        .filter_map(|(_, _, p)| p.as_ref().ok())
        .map(|(from, to)| (from.id, to.path.clone()))
        .collect();
    for (_, _, p) in &mut out {
        let Ok((_, to)) = p else { continue };
        if let Some((_, next)) = froms.iter().find(|(id, _)| *id == to.id) {
            *p = Err(format!(
                "{} is remapped too, to {next}; name that asset here",
                to.path
            ));
        }
    }
    out
}

/// Writes the remaps of `chain`'s languages, the active one's first and English's never,
/// resolved to ids through the project's index, as blob [`REMAPS_BLOB`] on the `luna.assets`
/// singleton: 16-byte records sorted by the first id. A pair the check refuses is left out and
/// logged, and the first pair for an asset wins.
pub(crate) fn write<'a>(
    registry: &mut Registry,
    files: impl Iterator<Item = &'a File> + Clone,
    chain: &[String],
) {
    let mut pairs: Vec<(u64, u64)> = Vec::new();
    for language in chain.iter().filter(|l| *l != "en") {
        let of: Vec<&File> = files.clone().filter(|f| f.language == *language).collect();
        for (file, r, p) in resolved(registry, &of) {
            match p {
                Ok((from, to)) if !pairs.iter().any(|p| p.0 == from.id) => {
                    pairs.push((from.id, to.id))
                }
                Ok(_) => {}
                Err(why) => log::warn!("luna.i18n: {}", located(&file.path, r.at, why)),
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
/// English, and every pair a language's tables hold that [`write`] leaves out, in the files'
/// order.
pub(crate) fn check(registry: &Registry, files: &[&File]) -> Vec<String> {
    let mut problems: Vec<(&str, String)> = Vec::new();
    for file in files.iter().filter(|f| f.language == "en") {
        problems.extend(
            file.assets
                .iter()
                .map(|r| (&file.path[..], english(&file.path, r))),
        );
    }
    let languages: std::collections::BTreeSet<&str> =
        files.iter().map(|f| &f.language[..]).collect();
    for language in languages.into_iter().filter(|l| *l != "en") {
        let of: Vec<&File> = files
            .iter()
            .copied()
            .filter(|f| f.language == language)
            .collect();
        for (file, r, p) in resolved(registry, &of) {
            if let Err(why) = p {
                problems.push((&file.path, located(&file.path, r.at, why)));
            }
        }
    }
    let mut out = Vec::new();
    for f in files {
        out.extend(
            problems
                .iter()
                .filter(|p| p.0 == f.path)
                .map(|p| p.1.clone()),
        );
    }
    out
}
