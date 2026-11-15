//! The import cache: `.luna-cache/imports/<id>.scene` below the project root holds the binary
//! scene an importer made for an asset, after a header naming the key it was made under, and
//! `<id>.cut.scene` the one a cook made of it cut to the characters it keeps, so a cook and a
//! game in development never import for each other. Any checkout rebuilds it, so it is never
//! committed.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::scene::AssetId;

const MAGIC: &[u8; 8] = b"LUNAIMPT";

fn file(root: &str, id: u64, cut: bool) -> PathBuf {
    let cut = if cut { ".cut" } else { "" };
    let name = format!("{}{cut}.scene", AssetId { id });
    Path::new(root).join(".luna-cache/imports").join(name)
}

/// The cached output of asset `id` when it was made under `key`, read once; an entry made under
/// another key is not read past its header. `cut` names the entry of the asset cut by a cook.
pub(crate) fn read(root: &str, id: u64, key: u128, cut: bool) -> Option<Vec<u8>> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let mut f = std::fs::File::open(file(root, id, cut)).ok()?;
    let mut head = [0; 24];
    f.read_exact(&mut head).ok()?;
    let held = head.strip_prefix(MAGIC)?.try_into().ok()?;
    if u128::from_le_bytes(held) != key {
        return None;
    }
    let mut scene = Vec::new();
    f.read_to_end(&mut scene).ok()?;
    Some(scene)
}

/// The bytes of the cached output of asset `id`, under whatever key it was made: what loading
/// it again reads, as near as can be said without hashing its source.
pub(crate) fn size(root: &str, id: u64) -> Option<u64> {
    let len = std::fs::metadata(file(root, id, false)).ok()?.len();
    Some(len.saturating_sub((MAGIC.len() + 16) as u64))
}

/// Writes the output of asset `id` made under `key`, through a temporary file renamed into
/// place, so a crash never leaves half an entry.
pub(crate) fn write(root: &str, id: u64, key: u128, cut: bool, scene: &[u8]) {
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&key.to_le_bytes());
    bytes.extend_from_slice(scene);
    let file = file(root, id, cut);
    if let Err(e) = crate::database::write_whole(&file, &bytes) {
        log::warn!("luna.assets: writing {}: {e}", file.display());
    }
}
