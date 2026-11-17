//! The pack (`.lpk`): one file of a cooked package. Entries are binary scenes of assets (by id
//! and path), raw files and text files (by path, id 0), stored uncompressed and 8-byte aligned
//! after a header, then the index, written last so cooking streams the entries out first:
//!
//! ```text
//! "LUNAPACK", u32 format (1), u32 flags (0)
//! entry data
//! index    u32 count, per entry sorted by (id, path): u64 id, u32 kind, u32 path (string
//!          offsets), u64 offset, u64 size, u32 flags; then u32 entry numbers sorted by path
//! strings  u32 length and UTF-8 each
//! trailer  u64 index offset
//! ```

use std::collections::BTreeMap;
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"LUNAPACK";
const FORMAT: u32 = 1;
const ROW: usize = 36;

/// An entry to write: an asset's binary scene (`id` and its path), or a raw or text file by
/// path (`id` 0). `kind` is the file's kind (`scene`, `import`, …), `raw` for raw files.
#[derive(Clone, Debug)]
pub struct PackEntry {
    pub id: u64,
    pub kind: String,
    pub path: String,
    pub data: Vec<u8>,
}

/// An entry of a read pack.
#[derive(Clone, Copy, Debug)]
pub struct Packed<'a> {
    pub id: u64,
    pub kind: &'a str,
    pub path: &'a str,
    pub data: &'a [u8],
}

struct Indexed {
    id: u64,
    kind: String,
    path: String,
    data: std::ops::Range<usize>,
}

/// A pack read and checked: its index in memory over the shared bytes, a mapped file natively
/// or bytes held in memory. Clones share them.
#[derive(Clone)]
pub struct Pack {
    bytes: Arc<dyn AsRef<[u8]> + Send + Sync>,
    index: Arc<[Indexed]>,
    by_path: Arc<[u32]>,
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(8), 0);
}

/// The bytes of a pack holding `entries`.
pub fn write_pack(mut entries: Vec<PackEntry>) -> Vec<u8> {
    entries.sort_by(|a, b| (a.id, &a.path).cmp(&(b.id, &b.path)));
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&FORMAT.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let mut at = Vec::new();
    for e in &entries {
        pad(&mut out);
        at.push(out.len());
        out.extend_from_slice(&e.data);
    }
    pad(&mut out);
    let index = out.len() as u64;
    let mut strings = Vec::new();
    let mut offsets = BTreeMap::new();
    let mut string = |s: &str| {
        *offsets.entry(s.to_string()).or_insert_with(|| {
            let o = strings.len() as u32;
            strings.extend_from_slice(&(s.len() as u32).to_le_bytes());
            strings.extend_from_slice(s.as_bytes());
            o
        })
    };
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (e, &at) in entries.iter().zip(&at) {
        out.extend_from_slice(&e.id.to_le_bytes());
        out.extend_from_slice(&string(&e.kind).to_le_bytes());
        out.extend_from_slice(&string(&e.path).to_le_bytes());
        out.extend_from_slice(&(at as u64).to_le_bytes());
        out.extend_from_slice(&(e.data.len() as u64).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    let mut by_path: Vec<u32> = (0..entries.len() as u32).collect();
    by_path.sort_by(|&a, &b| entries[a as usize].path.cmp(&entries[b as usize].path));
    for n in by_path {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.extend_from_slice(&strings);
    out.extend_from_slice(&index.to_le_bytes());
    out
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        b.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

impl std::fmt::Debug for Pack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.index.len();
        write!(f, "Pack {{ {n} entries, {} bytes }}", self.bytes().len())
    }
}

impl Pack {
    /// Reads a pack's index, checking that every offset, size and string lies inside it and
    /// that the index is sorted; an error says what is wrong. The pack keeps `bytes` as they
    /// are, without a copy.
    pub fn read(bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> Result<Pack, String> {
        let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(bytes);
        let b = (*bytes).as_ref();
        if b.len() < 24 || &b[..8] != MAGIC {
            return Err("not a pack: no `LUNAPACK` header".into());
        }
        let format = u32_at(b, 8).unwrap();
        if format != FORMAT {
            return Err(format!(
                "pack format {format} is not known; this build reads 1"
            ));
        }
        let bad = |what: &str| format!("a damaged pack: {what}");
        let end = b.len() - 8;
        let index = usize::try_from(u64_at(b, end).unwrap()).unwrap_or(usize::MAX);
        if index < 16 || index.checked_add(4).is_none_or(|i| i > end) {
            return Err(bad("the index offset is outside the file"));
        }
        let count = u32_at(b, index).unwrap() as usize;
        let rows = index + 4;
        let table = count
            .checked_mul(ROW + 4)
            .and_then(|n| n.checked_add(rows))
            .filter(|&t| t <= end)
            .ok_or_else(|| bad("the index runs past the file"))?;
        let strings = &b[table..end];
        let string = |o: u32| -> Option<String> {
            let o = o as usize;
            let n = u32_at(strings, o)? as usize;
            let start = o.checked_add(4)?;
            let s = strings.get(start..start.checked_add(n)?)?;
            String::from_utf8(s.to_vec()).ok()
        };
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let r = rows + i * ROW;
            let (id, offset, size) = (u64_at(b, r), u64_at(b, r + 16), u64_at(b, r + 24));
            let (id, offset, size) = (id.unwrap(), offset.unwrap(), size.unwrap());
            let kind = string(u32_at(b, r + 8).unwrap()).ok_or_else(|| bad("a kind string"))?;
            let path = string(u32_at(b, r + 12).unwrap()).ok_or_else(|| bad("a path string"))?;
            let start = usize::try_from(offset).unwrap_or(usize::MAX);
            let stop = usize::try_from(size)
                .ok()
                .and_then(|s| start.checked_add(s))
                .filter(|&s| start >= 16 && s <= index)
                .ok_or_else(|| bad(&format!("entry `{path}` lies outside the data")))?;
            entries.push(Indexed {
                id,
                kind,
                path,
                data: start..stop,
            });
        }
        let sorted = entries
            .windows(2)
            .all(|w| (w[0].id, &w[0].path) < (w[1].id, &w[1].path));
        if !sorted {
            return Err(bad("the index is not sorted by id and path"));
        }
        let by_path: Vec<u32> = (0..count)
            .map(|i| u32_at(b, rows + count * ROW + 4 * i).unwrap())
            .collect();
        let path = |n: &u32| entries.get(*n as usize).map(|e| &e.path);
        let in_order = by_path.iter().all(|n| path(n).is_some())
            && by_path.windows(2).all(|w| path(&w[0]) < path(&w[1]));
        if !in_order {
            return Err(bad("the path list is not sorted by path"));
        }
        Ok(Pack {
            bytes,
            index: entries.into(),
            by_path: by_path.into(),
        })
    }

    /// Maps the pack file at `path` and reads it ([`Pack::read`]): entries are read where the
    /// OS page cache holds them, and nothing copies the file into memory. The file must not
    /// change while the pack is in use.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn map(path: impl AsRef<std::path::Path>) -> Result<Pack, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        // SAFETY: a pack is not written while it is in use (a cook writes a new file and renames
        // it over the old one, which leaves this mapping's file as it was).
        let map = unsafe { memmap2::Mmap::map(&file) }.map_err(|e| e.to_string())?;
        Pack::read(map)
    }

    fn bytes(&self) -> &[u8] {
        (*self.bytes).as_ref()
    }

    fn entry<'a>(&'a self, e: &'a Indexed) -> Packed<'a> {
        Packed {
            id: e.id,
            kind: &e.kind,
            path: &e.path,
            data: &self.bytes()[e.data.clone()],
        }
    }

    /// The asset entry with id `id` (not 0).
    pub fn get(&self, id: u64) -> Option<Packed<'_>> {
        if id == 0 {
            return None;
        }
        let i = self.index.partition_point(|e| e.id < id);
        self.index
            .get(i)
            .filter(|e| e.id == id)
            .map(|e| self.entry(e))
    }

    /// The entry at `path`.
    /// A handle that names this pack's bytes while any is held, and keeps no bytes alive.
    pub(crate) fn identity(&self) -> std::sync::Weak<dyn AsRef<[u8]> + Send + Sync> {
        Arc::downgrade(&self.bytes)
    }

    pub fn get_path(&self, path: &str) -> Option<Packed<'_>> {
        let at = |n: &u32| &self.index[*n as usize];
        let i = self.by_path.partition_point(|n| at(n).path.as_str() < path);
        let e = at(self.by_path.get(i)?);
        (e.path == path).then(|| self.entry(e))
    }

    /// The entries whose paths start with `prefix`, sorted by path.
    pub fn list<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = Packed<'a>> + 'a {
        let at = |n: &u32| &self.index[*n as usize];
        let i = self
            .by_path
            .partition_point(|n| at(n).path.as_str() < prefix);
        self.by_path[i..]
            .iter()
            .map(at)
            .take_while(move |e| e.path.starts_with(prefix))
            .map(|e| self.entry(e))
    }

    /// Every entry, sorted by id and path.
    pub fn entries(&self) -> impl Iterator<Item = Packed<'_>> {
        self.index.iter().map(|e| self.entry(e))
    }
}
