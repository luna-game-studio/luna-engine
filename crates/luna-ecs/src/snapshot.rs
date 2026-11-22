//! The Registry snapshot and layout migration by field name.
//!
//! A snapshot is one binary blob (framing little-endian, component bytes native): the component
//! descriptors, the symbol table, the singleton list, the entity allocator, every row of the
//! components not flagged `TRANSIENT`, the blobs and, optionally, the channels' kept events.

use std::collections::{HashMap, HashSet};

use crate::entity::MAX_GENERATION;
use crate::registry::validate;
use crate::table::{Column, Table};
use crate::{
    BlobId, ChangeKind, ChannelDesc, ChannelId, ComponentDesc, ComponentFlags, ComponentId,
    EcsError, Entity, EventCursor, FieldDesc, FieldHint, Registry, ScalarKind, Symbol, Unit,
};

const MAGIC: &[u8; 8] = b"LUNASNAP";
/// The format number of the snapshots and tree snapshots this engine writes and reads.
pub const SNAPSHOT_FORMAT: u32 = 2;
const VERSION: u32 = SNAPSHOT_FORMAT;

/// `ScalarKind` by its discriminant.
const KINDS: [ScalarKind; 12] = {
    use ScalarKind::*;
    [U8, U16, U32, U64, I8, I16, I32, I64, F32, F64, Bool, Entity]
};

fn bad(why: impl Into<String>) -> EcsError {
    EcsError::InvalidSnapshot(why.into())
}

struct Out(Vec<u8>);

impl Out {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn len(&mut self, n: usize) {
        self.u32(n as u32);
    }
    fn bytes(&mut self, b: &[u8]) {
        self.len(b.len());
        self.0.extend_from_slice(b);
    }
    fn desc(&mut self, d: &ComponentDesc) {
        self.bytes(d.name.as_bytes());
        self.u32(d.size);
        self.u32(d.align);
        self.u32(d.flags.0);
        self.bytes(&d.default);
        self.len(d.fields.len());
        for f in &d.fields {
            self.bytes(f.name.as_bytes());
            self.u32(f.offset);
            self.u32(f.kind as u32);
            self.u32(f.count);
            self.hint(&f.hint);
        }
    }
    /// A tag (0 none, 1 unit, 2 values, 3 flags, 4 colour, 5 symbol) and its data.
    fn hint(&mut self, h: &FieldHint) {
        let mut named = |tag, pairs: &[(String, u64)]| {
            self.u32(tag);
            self.len(pairs.len());
            for (n, v) in pairs {
                self.bytes(n.as_bytes());
                self.u64(*v);
            }
        };
        match h {
            FieldHint::None => self.u32(0),
            FieldHint::Unit(u) => {
                self.u32(1);
                self.u32(*u as u32);
            }
            FieldHint::Values(v) => named(2, v),
            FieldHint::Flags(v) => named(3, v),
            FieldHint::Color { linear } => {
                self.u32(4);
                self.u32(*linear as u32);
            }
            FieldHint::Symbol => self.u32(5),
        }
    }
}

struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], EcsError> {
        if self.0.len() < n {
            return Err(bad("the snapshot is truncated"));
        }
        let (a, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(a)
    }
    fn u32(&mut self) -> Result<u32, EcsError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, EcsError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn bytes(&mut self) -> Result<&'a [u8], EcsError> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn str(&mut self) -> Result<&'a str, EcsError> {
        std::str::from_utf8(self.bytes()?).map_err(|_| bad("a name is not UTF-8"))
    }
    fn entity(&mut self) -> Result<Entity, EcsError> {
        let bits = self.u64()?;
        Entity::from_bits(bits)
            .filter(|e| e.provisional_index().is_none())
            .ok_or_else(|| bad(format!("{bits} is not an entity id")))
    }
    /// A count followed by that many items.
    fn list<T>(
        &mut self,
        mut f: impl FnMut(&mut Self) -> Result<T, EcsError>,
    ) -> Result<Vec<T>, EcsError> {
        let n = self.u32()?;
        let mut v = Vec::new();
        for _ in 0..n {
            v.push(f(self)?);
        }
        Ok(v)
    }
    fn desc(&mut self) -> Result<ComponentDesc, EcsError> {
        let name = self.str()?.to_string();
        let (size, align, flags) = (self.u32()?, self.u32()?, ComponentFlags(self.u32()?));
        let default = self.bytes()?.to_vec();
        let fields = self.list(|r| {
            Ok(FieldDesc {
                name: r.str()?.to_string(),
                offset: r.u32()?,
                kind: *KINDS
                    .get(r.u32()? as usize)
                    .ok_or_else(|| bad("unknown field kind"))?,
                count: r.u32()?,
                hint: r.hint()?,
            })
        })?;
        let d = ComponentDesc {
            name,
            size,
            align,
            fields,
            default,
            flags,
        };
        validate(&d).map_err(|_| bad(format!("descriptor `{}` is invalid", d.name)))?;
        Ok(d)
    }
    fn hint(&mut self) -> Result<FieldHint, EcsError> {
        let named = |r: &mut Self| r.list(|r| Ok((r.str()?.to_string(), r.u64()?)));
        Ok(match self.u32()? {
            0 => FieldHint::None,
            1 => FieldHint::Unit(
                Unit::ALL
                    .get(self.u32()? as usize)
                    .ok_or_else(|| bad("unknown unit"))?
                    .0,
            ),
            2 => FieldHint::Values(named(self)?),
            3 => FieldHint::Flags(named(self)?),
            4 => FieldHint::Color {
                linear: self.u32()? != 0,
            },
            5 => FieldHint::Symbol,
            _ => return Err(bad("unknown field hint")),
        })
    }
    /// `rows` values of `d`, each checked by [`valid_values`].
    fn values(&mut self, d: &ComponentDesc, rows: usize) -> Result<&'a [u8], EcsError> {
        let size = d.size as usize;
        let n = rows
            .checked_mul(size)
            .ok_or_else(|| bad("the snapshot is truncated"))?;
        let bytes = self.take(n)?;
        if size > 0 && !bytes.chunks_exact(size).all(|v| valid_values(d, v)) {
            return Err(bad(format!(
                "`{}` holds a bool or entity field no value of that kind has",
                d.name
            )));
        }
        Ok(bytes)
    }
}

/// Bool fields hold 0 or 1 and entity fields 0 or an entity id.
fn valid_values(d: &ComponentDesc, v: &[u8]) -> bool {
    d.fields.iter().all(|f| {
        (0..f.count as usize).all(|k| {
            let at = f.offset as usize + f.kind.size() as usize * k;
            match f.kind {
                ScalarKind::Bool => v[at] <= 1,
                ScalarKind::Entity => {
                    let bits = u64::from_ne_bytes(v[at..at + 8].try_into().unwrap());
                    bits == 0 || Entity::from_bits(bits).is_some()
                }
                _ => true,
            }
        })
    })
}

struct SavedTable<'a> {
    /// Indices into `Saved::descs`, ascending.
    ids: Vec<usize>,
    entities: Vec<Entity>,
    /// Per id, every row's bytes.
    columns: Vec<&'a [u8]>,
}

struct SavedChannel<'a> {
    desc: ChannelDesc,
    first: u64,
    /// Step, `resimulating`, record, payload.
    events: Vec<(u64, bool, &'a [u8], &'a [u8])>,
}

/// Blob index into `Saved::blob_names` and bytes.
type HeldBlobs<'a> = Vec<(u32, &'a [u8])>;

struct Saved<'a> {
    descs: Vec<ComponentDesc>,
    symbols: Vec<&'a str>,
    singletons: Vec<(u32, Entity)>,
    generations: Vec<u32>,
    free: Vec<Entity>,
    pending: Vec<Entity>,
    fresh: u32,
    tables: Vec<SavedTable<'a>>,
    blob_names: Vec<&'a str>,
    blobs: Vec<(Entity, HeldBlobs<'a>)>,
    channels: Option<Vec<SavedChannel<'a>>>,
}

fn parse(bytes: &[u8]) -> Result<Saved<'_>, EcsError> {
    let mut r = In(bytes);
    if r.take(8).ok() != Some(MAGIC) {
        return Err(bad("the bytes are not a Registry snapshot"));
    }
    let version = r.u32()?;
    if version != VERSION {
        return Err(bad(format!(
            "snapshot format {version} is not supported; this engine reads format {VERSION}"
        )));
    }
    let with_channels = r.u32()? != 0;
    let descs = r.list(In::desc)?;
    let mut names = HashSet::new();
    if let Some(d) = descs.iter().find(|d| !names.insert(&d.name)) {
        return Err(bad(format!("component `{}` is described twice", d.name)));
    }
    let symbols = r.list(In::str)?;
    let mut seen = HashSet::new();
    for s in &symbols {
        // Interning the names in order must give them their saved ids.
        let parent_first = s.rsplit_once('.').is_none_or(|(p, _)| seen.contains(p));
        if !parent_first || !seen.insert(*s) {
            return Err(bad(format!("symbol `{s}` is out of order or repeated")));
        }
    }
    let singletons = r.list(|r| Ok((r.u32()?, r.entity()?)))?;
    if singletons.iter().any(|&(s, _)| s as usize >= symbols.len()) {
        return Err(bad("a singleton names an unknown symbol"));
    }
    let generations = r.list(In::u32)?;
    let free = r.list(In::entity)?;
    let pending = r.list(In::entity)?;
    let fresh = r.u32()?;
    let tables = r.list(|r| {
        let ids = r.list(|r| Ok(r.u32()? as usize))?;
        if !ids.windows(2).all(|w| w[0] < w[1]) || ids.last().is_some_and(|&i| i >= descs.len()) {
            return Err(bad("a table lists unknown or unsorted components"));
        }
        let entities = r.list(In::entity)?;
        let columns = ids
            .iter()
            .map(|&i| r.values(&descs[i], entities.len()))
            .collect::<Result<_, _>>()?;
        Ok(SavedTable {
            ids,
            entities,
            columns,
        })
    })?;
    let blob_names = r.list(In::str)?;
    let blobs = r.list(|r| {
        let e = r.entity()?;
        let held = r.list(|r| Ok((r.u32()?, r.bytes()?)))?;
        if held.iter().any(|&(id, _)| id as usize >= blob_names.len()) {
            return Err(bad("an entity holds an unknown blob"));
        }
        Ok((e, held))
    })?;
    let channels = if with_channels {
        Some(r.list(|r| {
            let record = r.desc()?;
            let (capacity, payload_bytes, first) = (r.u32()?, r.u32()?, r.u64()?);
            if capacity == 0 {
                return Err(bad(format!("channel `{}` has no capacity", record.name)));
            }
            let events = r.list(|r| {
                let (step, resim) = (r.u64()?, r.u32()? != 0);
                Ok((step, resim, r.values(&record, 1)?, r.bytes()?))
            })?;
            Ok(SavedChannel {
                desc: ChannelDesc {
                    record,
                    capacity,
                    payload_bytes,
                },
                first,
                events,
            })
        })?)
    } else {
        None
    };
    if !r.0.is_empty() {
        return Err(bad("the snapshot has trailing bytes"));
    }
    let saved = Saved {
        descs,
        symbols,
        singletons,
        generations,
        free,
        pending,
        fresh,
        tables,
        blob_names,
        blobs,
        channels,
    };
    saved.check_ids()?;
    Ok(saved)
}

impl Saved<'_> {
    /// Live, free and reserved ids agree with the slots and appear once each, so the restored
    /// allocator never hands out a live id.
    fn check_ids(&self) -> Result<(), EcsError> {
        let gens = &self.generations;
        if gens.iter().any(|g| !(1..=MAX_GENERATION).contains(g))
            || gens.len() > self.fresh as usize
        {
            return Err(bad("the entity allocator is inconsistent"));
        }
        let generation = |e: Entity| gens.get(e.index() as usize).copied();
        let mut seen = HashSet::new();
        let mut once = |e: Entity, ok: bool| match ok && seen.insert(e.index()) {
            true => Ok(()),
            false => Err(bad(format!("entity {e:?} does not match the allocator"))),
        };
        let live = self.tables.iter().flat_map(|t| &t.entities);
        for &e in live.clone().chain(&self.free) {
            once(e, generation(e) == Some(e.generation()))?;
        }
        for &e in &self.pending {
            let next = generation(e).unwrap_or(1);
            once(e, e.index() < self.fresh && next == e.generation())?;
        }
        let live: HashSet<Entity> = live.copied().collect();
        if let Some((e, _)) = self.blobs.iter().find(|(e, _)| !live.contains(e)) {
            return Err(bad(format!("entity {e:?} holds blobs but has no row")));
        }
        Ok(())
    }
}

/// Appends a row's field bytes with zeros between them, so padding never reaches a snapshot.
fn row_bytes(d: &ComponentDesc, src: *const u8, out: &mut Vec<u8>) {
    if d.fields.is_empty() {
        // SAFETY: an opaque component's row is `size` bytes written from a byte slice.
        out.extend_from_slice(unsafe { std::slice::from_raw_parts(src, d.size as usize) });
        return;
    }
    let start = out.len();
    out.resize(start + d.size as usize, 0);
    for f in &d.fields {
        let (at, n) = (f.offset as usize, (f.kind.size() * f.count) as usize);
        // SAFETY: fields are initialized scalars inside the row (descriptors are validated).
        let field = unsafe { std::slice::from_raw_parts(src.add(at), n) };
        out[start + at..start + at + n].copy_from_slice(field);
    }
}

/// Writes the fields of `src` (laid out by `from`) into `dst` (laid out by `to` and holding its
/// default) by name: same kind is copied, a numeric kind change is converted with clamping,
/// arrays keep their common prefix. Fields `to` lacks are dropped; fields `from` lacks, or that
/// change to or from `entity`, keep the default.
fn migrate(from: &ComponentDesc, to: &ComponentDesc, src: &[u8], dst: &mut [u8]) {
    for f in &to.fields {
        let Some(g) = from.fields.iter().find(|g| g.name == f.name) else {
            continue;
        };
        let (fs, gs) = (f.kind.size() as usize, g.kind.size() as usize);
        for k in 0..f.count.min(g.count) as usize {
            let s = &src[g.offset as usize + gs * k..][..gs];
            convert(
                g.kind,
                s,
                f.kind,
                &mut dst[f.offset as usize + fs * k..][..fs],
            );
        }
    }
}

enum Num {
    Int(i128),
    Float(f64),
}

fn convert(from: ScalarKind, s: &[u8], to: ScalarKind, d: &mut [u8]) {
    use ScalarKind::*;
    if from == to {
        d.copy_from_slice(s);
        return;
    }
    macro_rules! ne {
        ($t:ty) => {
            <$t>::from_ne_bytes(s.try_into().unwrap())
        };
    }
    let n = match from {
        U8 | Bool => Num::Int(s[0] as i128),
        U16 => Num::Int(ne!(u16) as i128),
        U32 => Num::Int(ne!(u32) as i128),
        U64 => Num::Int(ne!(u64) as i128),
        I8 => Num::Int(ne!(i8) as i128),
        I16 => Num::Int(ne!(i16) as i128),
        I32 => Num::Int(ne!(i32) as i128),
        I64 => Num::Int(ne!(i64) as i128),
        F32 => Num::Float(ne!(f32) as f64),
        F64 => Num::Float(ne!(f64)),
        Entity => return,
    };
    // `as` from a float saturates and maps NaN to 0.
    let int = match n {
        Num::Int(i) => i,
        Num::Float(f) => f as i128,
    };
    let float = match n {
        Num::Int(i) => i as f64,
        Num::Float(f) => f,
    };
    macro_rules! clamp {
        ($t:ty) => {
            d.copy_from_slice(
                &(int.clamp(<$t>::MIN as i128, <$t>::MAX as i128) as $t).to_ne_bytes(),
            )
        };
    }
    match to {
        U8 => clamp!(u8),
        U16 => clamp!(u16),
        U32 => clamp!(u32),
        U64 => clamp!(u64),
        I8 => clamp!(i8),
        I16 => clamp!(i16),
        I32 => clamp!(i32),
        I64 => clamp!(i64),
        F32 => {
            d.copy_from_slice(&(float.clamp(f32::MIN as f64, f32::MAX as f64) as f32).to_ne_bytes())
        }
        F64 => d.copy_from_slice(&float.to_ne_bytes()),
        Bool => d[0] = (float != 0.0) as u8,
        Entity => {}
    }
}

fn log_dropped(from: &ComponentDesc, to: &ComponentDesc) {
    let lost: Vec<&str> = from
        .fields
        .iter()
        .filter(|f| !to.fields.iter().any(|g| g.name == f.name))
        .map(|f| f.name.as_str())
        .collect();
    if !lost.is_empty() {
        eprintln!(
            "component `{}` changed layout; its fields {lost:?} are dropped",
            from.name
        );
    }
}

/// Rewrites the entity fields of a value through `map`; ids outside it become 0 (none).
fn remap_entities(fields: &[FieldDesc], bytes: &mut [u8], map: &HashMap<Entity, Entity>) {
    for f in fields.iter().filter(|f| f.kind == ScalarKind::Entity) {
        for k in 0..f.count as usize {
            let at = f.offset as usize + 8 * k;
            let slot: &mut [u8; 8] = (&mut bytes[at..at + 8]).try_into().unwrap();
            let new = Entity::from_bits(u64::from_ne_bytes(*slot))
                .and_then(|e| map.get(&e))
                .map_or(0, |e| e.to_bits());
            *slot = new.to_ne_bytes();
        }
    }
}

/// Rewrites every symbol a field with the symbol hint holds with `f`.
fn remap_symbols(fields: &[FieldDesc], bytes: &mut [u8], f: &mut impl FnMut(u32) -> u32) {
    for field in fields.iter().filter(|f| f.hint == FieldHint::Symbol) {
        for k in 0..field.count as usize {
            let at = field.offset as usize + 4 * k;
            let slot: &mut [u8; 4] = (&mut bytes[at..at + 4]).try_into().unwrap();
            *slot = f(u32::from_ne_bytes(*slot)).to_ne_bytes();
        }
    }
}

impl Registry {
    /// Saves the Registry as bytes: descriptors, symbols, singletons, the entity allocator, rows of
    /// components not flagged `TRANSIENT`, blobs and, with `channels`, the channels' kept events.
    /// Change ticks and change logs are not saved. Saving a Registry restored from
    /// a snapshot gives the same bytes.
    pub fn snapshot(&self, channels: bool) -> Vec<u8> {
        let mut o = Out(MAGIC.to_vec());
        o.u32(VERSION);
        o.u32(channels as u32);
        o.len(self.components.len());
        for d in &self.components {
            o.desc(d);
        }
        o.len(self.symbols.names.len());
        for n in &self.symbols.names {
            o.bytes(n.as_bytes());
        }
        o.len(self.symbols.singletons.len());
        for &(s, e) in &self.symbols.singletons {
            o.u32(s.0);
            o.u64(e.to_bits());
        }
        let (gens, free, pending, fresh) = self.entities.state();
        o.len(gens.len());
        for g in gens {
            o.u32(g);
        }
        for ids in [free, pending] {
            o.len(ids.len());
            for e in ids {
                o.u64(e.to_bits());
            }
        }
        o.u32(fresh);
        // Tables that differ only in transient components are written as one, and the sets in
        // id order, so a restored Registry saves the same bytes.
        let mut groups: Vec<(Vec<ComponentId>, Vec<&Table>)> = Vec::new();
        for t in self.tables.iter().filter(|t| t.len() > 0) {
            let ids: Vec<_> = t
                .ids
                .iter()
                .copied()
                .filter(|id| {
                    !self.components[id.0 as usize]
                        .flags
                        .contains(ComponentFlags::TRANSIENT)
                })
                .collect();
            match groups.iter_mut().find(|g| g.0 == ids) {
                Some(g) => g.1.push(t),
                None => groups.push((ids, vec![t])),
            }
        }
        groups.sort_by(|a, b| a.0.cmp(&b.0));
        o.len(groups.len());
        for (ids, tables) in &groups {
            o.len(ids.len());
            for id in ids {
                o.u32(id.0);
            }
            o.len(tables.iter().map(|t| t.len()).sum());
            for e in tables.iter().flat_map(|t| &t.entities) {
                o.u64(e.to_bits());
            }
            for &id in ids {
                let d = &self.components[id.0 as usize];
                for t in tables {
                    let col = t.column(id).unwrap();
                    for row in 0..t.len() {
                        row_bytes(d, col.row_ptr(row), &mut o.0);
                    }
                }
            }
        }
        o.len(self.blob_names.len());
        for n in &self.blob_names {
            o.bytes(n.as_bytes());
        }
        let mut held: Vec<_> = self.blobs.iter().collect();
        held.sort_by_key(|(e, _)| **e);
        o.len(held.len());
        for (e, blobs) in held {
            o.u64(e.to_bits());
            o.len(blobs.len());
            for (id, b) in blobs {
                o.u32(id.0);
                o.bytes(b);
            }
        }
        if channels {
            o.len(self.channels.len());
            for (i, ch) in self.channels.iter().enumerate() {
                o.desc(&ch.desc.record);
                o.u32(ch.desc.capacity);
                o.u32(ch.desc.payload_bytes);
                o.u64(ch.first());
                let mut from = EventCursor {
                    channel: ChannelId(i as u32),
                    next: ch.first(),
                };
                let events = ch.read(&mut from).ok().unwrap();
                o.len(events.len());
                for ev in events {
                    o.u64(ev.step);
                    o.u32(ev.resimulating as u32);
                    o.0.extend_from_slice(ev.record);
                    o.bytes(ev.payload);
                }
            }
        }
        o.0
    }

    /// Saves `root` and its descendants as a snapshot of their own, for [`Registry::load_remapped`]:
    /// the entities numbered in pre-order from `root`, entity fields and links that point
    /// outside the tree cleared, only the components (not `TRANSIENT`) and blob names the tree
    /// uses, sorted by name, the names its symbol fields hold (an id without a name is saved as
    /// `u32::MAX`), and no singletons or channels. A tree saves the same bytes in any Registry.
    pub fn snapshot_tree(&self, root: Entity) -> Result<Vec<u8>, EcsError> {
        if !self.contains(root) {
            return Err(EcsError::DeadEntity(root));
        }
        let tree: Vec<Entity> = std::iter::once(root)
            .chain(self.descendants(root))
            .collect();
        let map: HashMap<Entity, Entity> = (0..)
            .zip(&tree)
            .map(|(i, &e)| (e, Entity::new(i, 1)))
            .collect();
        let row_of = |e: Entity| {
            let loc = self.entities.location(e).unwrap();
            (&self.tables[loc.table as usize], loc.row as usize)
        };
        let saved = |id: &ComponentId| {
            !self.components[id.0 as usize]
                .flags
                .contains(ComponentFlags::TRANSIENT)
        };
        let mut comps: Vec<ComponentId> = tree
            .iter()
            .flat_map(|&e| row_of(e).0.ids.iter().copied().filter(saved))
            .collect();
        comps.sort_by(|a, b| {
            self.components[a.0 as usize]
                .name
                .cmp(&self.components[b.0 as usize].name)
        });
        comps.dedup();
        let mut blob_ids: Vec<BlobId> = tree
            .iter()
            .flat_map(|e| self.blobs_of(*e).map(|(id, _)| id))
            .collect();
        blob_ids.sort_by_key(|id| &self.blob_names[id.0 as usize]);
        blob_ids.dedup();

        // The names the tree's symbol fields hold, parents first; the rows hold indices into
        // them. The list goes before the rows, so the rows are written to `o` after it.
        let mut names: Vec<&str> = Vec::new();
        let mut local: HashMap<u32, u32> = HashMap::new();
        let mut local_symbol = |s: u32| {
            if let Some(&i) = local.get(&s) {
                return i;
            }
            if self.symbol_name(Symbol(s)).is_none() {
                return u32::MAX;
            }
            let mut chain = vec![Symbol(s)];
            while let Some(p) = self.symbol_parent(*chain.last().unwrap()) {
                if local.contains_key(&p.0) {
                    break;
                }
                chain.push(p);
            }
            for c in chain.into_iter().rev() {
                local.insert(c.0, names.len() as u32);
                names.push(self.symbol_name(c).unwrap());
            }
            local[&s]
        };
        let mut head = Out(MAGIC.to_vec());
        head.u32(VERSION);
        head.u32(0);
        head.len(comps.len());
        for id in &comps {
            head.desc(&self.components[id.0 as usize]);
        }
        let mut o = Out(Vec::new());
        o.len(0); // singletons
        o.len(tree.len());
        for _ in &tree {
            o.u32(1);
        }
        o.len(0); // free
        o.len(0); // pending
        o.len(tree.len());
        // Local component indices of each entity, grouped into tables.
        let mut groups: Vec<(Vec<usize>, Vec<Entity>)> = Vec::new();
        for &e in &tree {
            let held: Vec<usize> = (0..comps.len())
                .filter(|&i| row_of(e).0.column(comps[i]).is_some())
                .collect();
            match groups.iter_mut().find(|g| g.0 == held) {
                Some(g) => g.1.push(e),
                None => groups.push((held, vec![e])),
            }
        }
        groups.sort();
        o.len(groups.len());
        let mut row = Vec::new();
        for (held, es) in &groups {
            o.len(held.len());
            for &i in held {
                o.u32(i as u32);
            }
            o.len(es.len());
            for e in es {
                o.u64(map[e].to_bits());
            }
            for &i in held {
                let d = &self.components[comps[i].0 as usize];
                for &e in es {
                    let (t, r) = row_of(e);
                    row.clear();
                    row_bytes(d, t.column(comps[i]).unwrap().row_ptr(r), &mut row);
                    remap_entities(&d.fields, &mut row, &map);
                    remap_symbols(&d.fields, &mut row, &mut local_symbol);
                    o.0.extend_from_slice(&row);
                }
            }
        }
        head.len(names.len());
        for n in names {
            head.bytes(n.as_bytes());
        }
        head.0.append(&mut o.0);
        let mut o = head;
        o.len(blob_ids.len());
        for id in &blob_ids {
            o.bytes(self.blob_names[id.0 as usize].as_bytes());
        }
        let holders: Vec<Entity> = tree
            .iter()
            .copied()
            .filter(|&e| self.blobs_of(e).next().is_some())
            .collect();
        o.len(holders.len());
        for e in holders {
            o.u64(map[&e].to_bits());
            let mut held: Vec<(usize, &[u8])> = self
                .blobs_of(e)
                .map(|(id, b)| (blob_ids.iter().position(|&i| i == id).unwrap(), b))
                .collect();
            held.sort_by_key(|h| h.0);
            o.len(held.len());
            for (i, b) in held {
                o.u32(i as u32);
                o.bytes(b);
            }
        }
        Ok(o.0)
    }

    /// Replaces the Registry's entities, blobs, symbols and singletons (and channel contents, if
    /// the snapshot has them) with a snapshot's, keeping entity ids, symbol ids and the
    /// allocator's free order. Components are matched by name: one this Registry lacks is
    /// registered from the snapshot's descriptor, one registered with another layout is
    /// migrated by field name. Names this Registry interned that the snapshot lacks are interned
    /// after the snapshot's. Every change log reader gets `None` next. Nothing changes if the
    /// bytes are not a valid snapshot or its channels include one with a temporary send block.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), EcsError> {
        let s = parse(bytes)?;
        if let Some(blocked) = self
            .blocked_event_channel()
            .and_then(|id| self.channel_desc(id))
            && s.channels
                .iter()
                .flatten()
                .any(|c| c.desc.record.name == blocked.record.name)
        {
            return Err(EcsError::ChannelSendDenied(blocked.record.name.clone()));
        }
        let ids = self.map_components(&s.descs);
        for t in &mut self.tables {
            t.clear();
        }
        self.blobs.clear();
        let (free, pending) = (s.free.clone(), s.pending.clone());
        self.entities
            .restore(&s.generations, free, pending, s.fresh);
        self.one_tick(|w| {
            for t in &s.tables {
                for (row, &e) in t.entities.iter().enumerate() {
                    let parts = w.row_parts(&s, t, row, &ids);
                    w.place_empty(e);
                    w.insert_parts(e, &parts);
                }
            }
            w.restore_blobs(&s, |e| e);
        });
        let old = std::mem::take(&mut self.symbols);
        for n in s
            .symbols
            .iter()
            .copied()
            .chain(old.names.iter().map(String::as_str))
        {
            self.intern(n);
        }
        self.symbols.singletons = s.singletons.iter().map(|&(n, e)| (Symbol(n), e)).collect();
        for c in s.channels.iter().flatten() {
            let id = match self.channel_id(&c.desc.record.name) {
                Some(id) => id,
                None => self
                    .register_channel(c.desc.clone())
                    .expect("validated when read"),
            };
            let ch = &mut self.channels[id.0 as usize];
            ch.reset(c.first);
            let to = ch.desc.record.clone();
            for &(step, resim, record, payload) in &c.events {
                let record = migrated(&c.desc.record, &to, record);
                // An event over this Registry's payload bound is left out.
                let _ = ch.send(&record, payload, (step, resim));
            }
        }
        self.drop_change_logs();
        self.event_tails_at_restore.clear();
        self.event_tails_at_restore
            .extend(self.channels.iter().map(|channel| channel.end()));
        self.restore_revision = self.restore_revision.wrapping_add(1);
        Ok(())
    }

    /// Loads a snapshot's entities into this Registry as new entities and returns `(saved, new)`
    /// id pairs in the snapshot's row order. Entity fields are rewritten to the new ids (ids of
    /// entities outside the snapshot become 0); a saved singleton whose name is a live singleton
    /// here loads onto that entity. Components are matched by name and migrated as in
    /// [`Registry::restore`]. Fields saved and loaded with the symbol hint are rewritten to
    /// this Registry's ids (`u32::MAX` for an id the snapshot has no name for). Channel contents
    /// are not loaded.
    pub fn load_remapped(&mut self, bytes: &[u8]) -> Result<Vec<(Entity, Entity)>, EcsError> {
        let s = parse(bytes)?;
        let ids = self.map_components(&s.descs);
        let saved_symbols: Vec<Vec<FieldDesc>> =
            s.descs
                .iter()
                .zip(&ids)
                .map(|(saved, id)| {
                    self.components[id.0 as usize]
                        .fields
                        .iter()
                        .filter(|field| field.hint == FieldHint::Symbol)
                        .filter_map(|field| {
                            let old = saved.fields.iter().find(|old| {
                                old.name == field.name && old.hint == FieldHint::Symbol
                            })?;
                            Some(FieldDesc {
                                count: field.count.min(old.count),
                                ..field.clone()
                            })
                        })
                        .collect()
                })
                .collect();
        let symbols: Vec<u32> = s.symbols.iter().map(|n| self.intern(n).0).collect();
        let mut symbol = |old: u32| symbols.get(old as usize).copied().unwrap_or(u32::MAX);
        let named: HashMap<Entity, &str> = s
            .singletons
            .iter()
            .map(|&(n, e)| (e, s.symbols[n as usize]))
            .collect();
        Ok(self.one_tick(|w| {
            let mut map = HashMap::new();
            let mut pairs = Vec::new();
            for &e in s.tables.iter().flat_map(|t| &t.entities) {
                let new = match named.get(&e) {
                    Some(name) => w.singleton(name),
                    None => w.spawn_empty(),
                };
                map.insert(e, new);
                pairs.push((e, new));
            }
            for t in &s.tables {
                for (row, e) in t.entities.iter().enumerate() {
                    let mut parts = w.row_parts(&s, t, row, &ids);
                    for ((id, bytes), &saved) in parts.iter_mut().zip(&t.ids) {
                        let fields = &w.components[id.0 as usize].fields;
                        remap_entities(fields, bytes, &map);
                        remap_symbols(&saved_symbols[saved], bytes, &mut symbol);
                    }
                    w.insert_parts(map[e], &parts);
                }
            }
            w.restore_blobs(&s, |e| map[&e]);
            pairs
        }))
    }

    /// Changes the layout of a registered component to `desc`, converting every row by field
    /// name (see [`Registry::restore`]), stamping and logging each as written; registers `desc` if
    /// the name is new. Fails with `LayoutMismatch` for a component a Rust type registered.
    pub fn migrate_component(&mut self, desc: ComponentDesc) -> Result<ComponentId, EcsError> {
        let Some(id) = self.component_id_by_name(&desc.name) else {
            return self.register_dynamic(desc);
        };
        if self.components[id.0 as usize].same_layout(&desc) {
            return Ok(id);
        }
        validate(&desc)?;
        if self.is_typed(id) {
            return Err(EcsError::LayoutMismatch(desc.name));
        }
        let old = std::mem::replace(&mut self.components[id.0 as usize], desc.clone());
        self.layout_revision = self.layout_revision.wrapping_add(1);
        log_dropped(&old, &desc);
        let tick = self.write_tick();
        let default = desc.default_bytes();
        let (mut src, mut written) = (Vec::new(), Vec::new());
        for table in &mut self.tables {
            let Some(c) = table.column_index(id) else {
                continue;
            };
            let mut col = Column::new(desc.size as usize);
            for row in 0..table.len() {
                src.clear();
                row_bytes(&old, table.columns[c].row_ptr(row), &mut src);
                col.push_row(tick);
                let dst = col.row_mut(row);
                dst.copy_from_slice(&default);
                migrate(&old, &desc, &src, dst);
            }
            table.columns[c] = col;
            written.extend_from_slice(&table.entities);
        }
        for e in written {
            self.log_change(id, e, ChangeKind::Written);
        }
        Ok(id)
    }

    /// This Registry's id for each saved descriptor, registering the ones it lacks.
    fn map_components(&mut self, descs: &[ComponentDesc]) -> Vec<ComponentId> {
        descs
            .iter()
            .map(|d| match self.component_id_by_name(&d.name) {
                Some(id) => {
                    log_dropped(d, &self.components[id.0 as usize]);
                    id
                }
                None => self
                    .register_dynamic(d.clone())
                    .expect("validated when read"),
            })
            .collect()
    }

    /// Row `row` of a saved table as (id, bytes) in this Registry's layouts.
    fn row_parts(
        &self,
        s: &Saved,
        t: &SavedTable,
        row: usize,
        ids: &[ComponentId],
    ) -> Vec<(ComponentId, Vec<u8>)> {
        t.ids
            .iter()
            .zip(&t.columns)
            .map(|(&i, col)| {
                let from = &s.descs[i];
                let size = from.size as usize;
                let to = &self.components[ids[i].0 as usize];
                (ids[i], migrated(from, to, &col[row * size..][..size]))
            })
            .collect()
    }

    fn insert_parts(&mut self, e: Entity, parts: &[(ComponentId, Vec<u8>)]) {
        let parts: Vec<_> = parts.iter().map(|(id, b)| (*id, &b[..])).collect();
        self.write_raw(e, &parts)
            .expect("bytes are in this Registry's layouts");
    }

    fn restore_blobs(&mut self, s: &Saved, entity: impl Fn(Entity) -> Entity) {
        let ids: Vec<BlobId> = s.blob_names.iter().map(|n| self.register_blob(n)).collect();
        for (e, held) in &s.blobs {
            for &(i, bytes) in held {
                self.set_blob(entity(*e), ids[i as usize], bytes);
            }
        }
    }
}

/// `src` (laid out by `from`) in `to`'s layout.
fn migrated(from: &ComponentDesc, to: &ComponentDesc, src: &[u8]) -> Vec<u8> {
    if from.same_layout(to) {
        return src.to_vec();
    }
    let mut dst = to.default_bytes();
    migrate(from, to, src, &mut dst);
    dst
}
