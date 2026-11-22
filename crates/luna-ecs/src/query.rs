use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use crate::hierarchy::{DISABLED, PREFAB};
use crate::registry::MAX_TICK_AGE;
use crate::schedule::Need;
use crate::{Commands, Component, ComponentFlags, ComponentId, EcsError, Entity, Registry};

/// One term of a query: what a row hands to the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Entity,
    Read(ComponentId),
    /// Typed queries mark the rows written through [`Mut`]; raw chunk runs stamp every row
    /// they hand out, since raw writes cannot be seen.
    Write(ComponentId),
    /// Raw chunk runs stamp only the rows the callback marks ([`RawChunk::mark_changed`]).
    WriteMarked(ComponentId),
}

impl Access {
    fn writes(self) -> Option<ComponentId> {
        match self {
            Access::Write(id) | Access::WriteMarked(id) => Some(id),
            _ => None,
        }
    }
}

/// Engine-level query description, shared by typed queries, C and scripts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryDesc {
    pub terms: Vec<Access>,
    pub with: Vec<ComponentId>,
    pub without: Vec<ComponentId>,
    /// Rows match only if each of these components changed since the query's last run.
    pub changed: Vec<ComponentId>,
}

impl QueryDesc {
    fn validate(&self) -> Result<(), EcsError> {
        for (i, t) in self.terms.iter().enumerate() {
            if let Some(id) = t.writes() {
                let clash = self.terms.iter().enumerate().any(|(j, o)| {
                    j != i
                        && matches!(o, Access::Read(x) | Access::Write(x) | Access::WriteMarked(x) if *x == id)
                });
                if clash {
                    return Err(EcsError::AccessConflict(id));
                }
            }
        }
        Ok(())
    }

    fn required(&self) -> impl Iterator<Item = ComponentId> + '_ {
        let terms = self.terms.iter().filter_map(|t| match t {
            Access::Read(id) | Access::Write(id) | Access::WriteMarked(id) => Some(*id),
            Access::Entity => None,
        });
        terms
            .chain(self.with.iter().copied())
            .chain(self.changed.iter().copied())
    }

    fn matches(&self, table: &crate::table::Table) -> bool {
        let has = |id| table.column_index(id).is_some();
        // Prefab and disabled entities match only queries that name their tag.
        let hidden = |id| has(id) && !self.required().any(|r| r == id);
        self.required().all(has)
            && !self.without.iter().copied().any(has)
            && !hidden(PREFAB)
            && !hidden(DISABLED)
    }
}

/// A contiguous run of matching rows, for C, hot modules and scripts.
/// `columns[i]` points at the first row of term `i` (entity ids for `Access::Entity`).
pub struct RawChunk<'a> {
    pub entities: &'a [Entity],
    pub columns: &'a [*mut u8],
    pub len: usize,
    /// One byte per row for the query's `WriteMarked` terms: a nonzero byte marks the row
    /// written. Null when the query has none. Read when the callback returns.
    pub marks: *mut u8,
}

impl RawChunk<'_> {
    /// Marks `row` written in every `WriteMarked` term. Does nothing when the query has none.
    pub fn mark_changed(&self, row: usize) {
        assert!(row < self.len, "row {row} out of a {}-row chunk", self.len);
        if !self.marks.is_null() {
            // SAFETY: `marks` holds `len` bytes for this chunk.
            unsafe { *self.marks.add(row) = 1 };
        }
    }
}

/// A component handed out by a write term: reading is free, the first write stamps the row's
/// changed tick and logs the row if the component's changes are tracked.
pub struct Mut<'a, T> {
    value: &'a mut T,
    ticks: *mut u32,
    row: u32,
    this_run: u32,
    marks: *mut Vec<u32>,
}

impl<T> Deref for Mut<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.value
    }
}

impl<T> DerefMut for Mut<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: `ticks` is the column's tick array and `row` the value's row; `marks` is this
        // row range's list for the term.
        unsafe { stamp(self.ticks, self.row as usize, self.this_run, self.marks) };
        self.value
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Mut<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.value.fmt(f)
    }
}

/// Stamps `row` with `this_run` and records it in `marks` (unless null). A row already stamped
/// with this tick was logged by whoever stamped it.
///
/// # Safety
/// `ticks` must cover `row`; `marks` must be null or valid and not borrowed elsewhere.
#[inline]
unsafe fn stamp(ticks: *mut u32, row: usize, this_run: u32, marks: *mut Vec<u32>) {
    let t = unsafe { &mut *ticks.add(row) };
    if *t != this_run {
        *t = this_run;
        if !marks.is_null() {
            unsafe { (*marks).push(row as u32) };
        }
    }
}

/// Where one term's values, ticks and marks live in one table, for one query run.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct TermPtr {
    data: *mut u8,
    ticks: *mut u32,
    marks: *mut Vec<u32>,
    this_run: u32,
}

/// Typed query terms: `Entity`, `&T`, `&mut T` and tuples of them.
///
/// # Safety
/// `terms` must push exactly one access per term `fetch` consumes, and `item` and `slice` must
/// only create references the access allows.
pub unsafe trait QueryData {
    type Item<'a>;
    /// A run of rows: `&[Entity]`, `&[T]`, `&mut [T]` and tuples of them.
    type Slice<'a>;
    type Fetch: Copy;
    fn terms(registry: &mut Registry, out: &mut Vec<Access>);
    fn fetch(terms: &mut std::slice::Iter<'_, TermPtr>) -> Self::Fetch;
    /// # Safety
    /// `row` must be in bounds of the table the fetch was built from.
    unsafe fn item<'a>(fetch: Self::Fetch, row: usize) -> Self::Item<'a>;
    /// # Safety
    /// Rows `start..start + len` must be in bounds of the table the fetch was built from.
    unsafe fn slice<'a>(fetch: Self::Fetch, start: usize, len: usize) -> Self::Slice<'a>;
}

unsafe impl QueryData for Entity {
    type Item<'a> = Entity;
    type Slice<'a> = &'a [Entity];
    type Fetch = *const Entity;
    fn terms(_: &mut Registry, out: &mut Vec<Access>) {
        out.push(Access::Entity);
    }
    fn fetch(terms: &mut std::slice::Iter<'_, TermPtr>) -> Self::Fetch {
        terms.next().unwrap().data as *const Entity
    }
    unsafe fn item<'a>(f: Self::Fetch, row: usize) -> Self::Item<'a> {
        unsafe { *f.add(row) }
    }
    unsafe fn slice<'a>(f: Self::Fetch, start: usize, len: usize) -> &'a [Entity] {
        unsafe { std::slice::from_raw_parts(f.add(start), len) }
    }
}

unsafe impl<T: Component> QueryData for &T {
    type Item<'a> = &'a T;
    type Slice<'a> = &'a [T];
    type Fetch = *const T;
    fn terms(registry: &mut Registry, out: &mut Vec<Access>) {
        out.push(Access::Read(registry.register::<T>()));
    }
    fn fetch(terms: &mut std::slice::Iter<'_, TermPtr>) -> Self::Fetch {
        terms.next().unwrap().data as *const T
    }
    unsafe fn item<'a>(f: Self::Fetch, row: usize) -> &'a T {
        unsafe { &*f.add(row) }
    }
    unsafe fn slice<'a>(f: Self::Fetch, start: usize, len: usize) -> &'a [T] {
        unsafe { std::slice::from_raw_parts(f.add(start), len) }
    }
}

unsafe impl<T: Component> QueryData for &mut T {
    type Item<'a> = Mut<'a, T>;
    /// Every row of the slice counts as written.
    type Slice<'a> = &'a mut [T];
    type Fetch = TermPtr;
    fn terms(registry: &mut Registry, out: &mut Vec<Access>) {
        out.push(Access::Write(registry.register::<T>()));
    }
    fn fetch(terms: &mut std::slice::Iter<'_, TermPtr>) -> Self::Fetch {
        *terms.next().unwrap()
    }
    unsafe fn item<'a>(f: Self::Fetch, row: usize) -> Mut<'a, T> {
        Mut {
            value: unsafe { &mut *(f.data as *mut T).add(row) },
            ticks: f.ticks,
            row: row as u32,
            this_run: f.this_run,
            marks: f.marks,
        }
    }
    unsafe fn slice<'a>(f: Self::Fetch, start: usize, len: usize) -> &'a mut [T] {
        unsafe { std::slice::from_raw_parts_mut((f.data as *mut T).add(start), len) }
    }
}

unsafe impl QueryData for () {
    type Item<'a> = ();
    type Slice<'a> = ();
    type Fetch = ();
    fn terms(_: &mut Registry, _: &mut Vec<Access>) {}
    fn fetch(_: &mut std::slice::Iter<'_, TermPtr>) {}
    unsafe fn item<'a>(_: (), _: usize) -> Self::Item<'a> {}
    unsafe fn slice<'a>(_: (), _: usize, _: usize) -> Self::Slice<'a> {}
}

macro_rules! impl_query_tuple {
    ($($q:ident $i:tt),*) => {
        unsafe impl<$($q: QueryData),*> QueryData for ($($q,)*) {
            type Item<'a> = ($($q::Item<'a>,)*);
            type Slice<'a> = ($($q::Slice<'a>,)*);
            type Fetch = ($($q::Fetch,)*);
            fn terms(registry: &mut Registry, out: &mut Vec<Access>) {
                $($q::terms(registry, out);)*
            }
            fn fetch(terms: &mut std::slice::Iter<'_, TermPtr>) -> Self::Fetch {
                ($($q::fetch(terms),)*)
            }
            unsafe fn item<'a>(f: Self::Fetch, row: usize) -> Self::Item<'a> {
                unsafe { ($($q::item(f.$i, row),)*) }
            }
            unsafe fn slice<'a>(f: Self::Fetch, start: usize, len: usize) -> Self::Slice<'a> {
                unsafe { ($($q::slice(f.$i, start, len),)*) }
            }
        }
    };
}
impl_query_tuple!(A 0);
impl_query_tuple!(A 0, B 1);
impl_query_tuple!(A 0, B 1, C 2);
impl_query_tuple!(A 0, B 1, C 2, D 3);
impl_query_tuple!(A 0, B 1, C 2, D 3, E 4);
impl_query_tuple!(A 0, B 1, C 2, D 3, E 4, F 5);
impl_query_tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
impl_query_tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);

#[derive(Clone, Copy)]
enum Filter {
    With,
    Without,
    Changed,
}

/// Rows a row range marked written, per term; empty when no write term is logged.
type Marks = Vec<Vec<u32>>;

/// Column index standing for the entity list in a matched table's column list.
const ENTITY_COLUMN: u32 = u32::MAX;

/// Below this many matched rows `for_each_auto` runs serially: splitting work across threads
/// costs more than it saves on smaller passes.
const PAR_MIN_ROWS: usize = 32_768;

/// Raw pointers into one non-empty matched table, valid for the duration of one query run.
#[derive(Clone, Copy)]
struct TablePtrs<'a> {
    table: u32,
    entities: *const Entity,
    len: usize,
    terms: &'a [TermPtr],
    sizes: &'a [usize],
    changed_ticks: &'a [*const u32],
}

// SAFETY: tasks only touch disjoint row ranges of these pointers while the Registry is borrowed
// mutably by the query run.
unsafe impl Send for TablePtrs<'_> {}
unsafe impl Sync for TablePtrs<'_> {}

fn is_newer(tick: u32, last_run: u32) -> bool {
    (tick.wrapping_sub(last_run) as i32) > 0
}

/// The ticks of one query run.
#[derive(Clone, Copy)]
struct Run {
    this: u32,
    /// The last run's tick, moved up to `MAX_TICK_AGE` ago if older.
    last: u32,
    /// `this` as a full tick count.
    now: u64,
}

/// Pointers into every non-empty matched table for the current run, flattened per table.
#[derive(Default)]
struct RunPtrs {
    /// `(table, entities, len)` per non-empty matched table.
    tables: Vec<(u32, *const Entity, usize)>,
    /// One per term per table.
    terms: Vec<TermPtr>,
    /// `changed_per_table` per table.
    changed_ticks: Vec<*const u32>,
    changed_per_table: usize,
    /// Byte size of each term's values.
    sizes: Vec<usize>,
    /// Which terms write a component whose changes are logged.
    logged: Vec<bool>,
}

impl RunPtrs {
    fn table(&self, k: usize) -> TablePtrs<'_> {
        let (table, entities, len) = self.tables[k];
        let (nt, nc) = (self.sizes.len(), self.changed_per_table);
        TablePtrs {
            table,
            entities,
            len,
            terms: &self.terms[k * nt..(k + 1) * nt],
            sizes: &self.sizes,
            changed_ticks: &self.changed_ticks[k * nc..(k + 1) * nc],
        }
    }
}

/// Buffers a raw chunk run reuses for each chunk it hands out.
#[derive(Default)]
struct ChunkBufs {
    columns: Vec<*mut u8>,
    mask: Vec<u8>,
}

/// What a query reuses from run to run, so a kept query allocates nothing per run.
#[derive(Default)]
struct Scratch {
    ptrs: RunPtrs,
    marks: Marks,
    marked_terms: Vec<TermPtr>,
    chunk: ChunkBufs,
}

// SAFETY: the pointers are only dereferenced during a run, which borrows the Registry mutably;
// between runs they are stale and never read.
unsafe impl Send for Scratch {}
unsafe impl Sync for Scratch {}

/// Copies `terms` into `out`, pointing logged write terms at a mark list each in `marks`.
fn point_marks(terms: &[TermPtr], logged: &[bool], marks: &mut Marks, out: &mut Vec<TermPtr>) {
    marks.resize_with(terms.len(), Vec::new);
    let base = marks.as_mut_ptr();
    out.clear();
    out.extend(
        terms
            .iter()
            .zip(logged)
            .enumerate()
            .map(|(i, (t, &l))| TermPtr {
                marks: if l {
                    base.wrapping_add(i)
                } else {
                    std::ptr::null_mut()
                },
                ..*t
            }),
    );
}

/// Stamps rows `s..e` of `Write` terms, and the rows `mask` marks of `WriteMarked` terms.
///
/// # Safety
/// The rows must be in bounds and visited by no other call; `terms` match `access`.
unsafe fn stamp_span(
    access: &[Access],
    terms: &[TermPtr],
    s: usize,
    e: usize,
    this_run: u32,
    mask: &[u8],
) {
    for (a, t) in access.iter().zip(terms) {
        match a {
            Access::Write(_) => {
                for row in s..e {
                    unsafe { stamp(t.ticks, row, this_run, t.marks) };
                }
            }
            Access::WriteMarked(_) => {
                for (i, _) in mask.iter().enumerate().filter(|(_, m)| **m != 0) {
                    unsafe { stamp(t.ticks, s + i, this_run, t.marks) };
                }
            }
            _ => {}
        }
    }
}

impl TablePtrs<'_> {
    /// Calls `f` for each row in `start..end` passing the changed filters.
    ///
    /// # Safety
    /// Rows `start..end` must be in bounds and not visited concurrently by another call.
    unsafe fn rows(&self, start: usize, end: usize, last_run: u32, mut f: impl FnMut(usize)) {
        if self.changed_ticks.is_empty() {
            (start..end).for_each(f);
            return;
        }
        for row in start..end {
            if self
                .changed_ticks
                .iter()
                .all(|t| is_newer(unsafe { *t.add(row) }, last_run))
            {
                f(row);
            }
        }
    }

    /// Calls `f(s, e)` for each run `s..e` of consecutive matching rows in `start..end`.
    ///
    /// # Safety
    /// As for [`TablePtrs::rows`].
    unsafe fn spans(
        &self,
        start: usize,
        end: usize,
        last_run: u32,
        mut f: impl FnMut(usize, usize),
    ) {
        if self.changed_ticks.is_empty() {
            if start < end {
                f(start, end);
            }
            return;
        }
        let mut span: Option<(usize, usize)> = None;
        unsafe {
            self.rows(start, end, last_run, |row| {
                span = match span {
                    Some((s, e)) if e == row => Some((s, row + 1)),
                    Some((s, e)) => {
                        f(s, e);
                        Some((row, row + 1))
                    }
                    None => Some((row, row + 1)),
                }
            });
        }
        if let Some((s, e)) = span {
            f(s, e);
        }
    }

    /// Calls `f` with each run of consecutive matching rows in `start..end` as a raw chunk,
    /// then stamps the rows of `Write` terms and the marked rows of `WriteMarked` terms.
    ///
    /// # Safety
    /// As for [`TablePtrs::rows`]; `terms` match `access`.
    #[allow(clippy::too_many_arguments)]
    unsafe fn raw_chunks(
        &self,
        start: usize,
        end: usize,
        run: Run,
        access: &[Access],
        terms: &[TermPtr],
        bufs: &mut ChunkBufs,
        mut f: impl FnMut(RawChunk<'_>),
    ) {
        let marked = access.iter().any(|a| matches!(a, Access::WriteMarked(_)));
        unsafe {
            self.spans(start, end, run.last, |s, e| {
                bufs.columns.clear();
                bufs.columns.extend(
                    terms
                        .iter()
                        .zip(self.sizes)
                        .map(|(t, size)| t.data.wrapping_add(s * size)),
                );
                bufs.mask.clear();
                if marked {
                    bufs.mask.resize(e - s, 0);
                }
                // SAFETY: the entity pointer covers every row of the table.
                let entities = std::slice::from_raw_parts(self.entities.add(s), e - s);
                f(RawChunk {
                    entities,
                    columns: &bufs.columns,
                    len: e - s,
                    marks: if marked {
                        bufs.mask.as_mut_ptr()
                    } else {
                        std::ptr::null_mut()
                    },
                });
                stamp_span(access, terms, s, e, run.this, &bufs.mask);
            });
        }
    }
}

/// Splits matched tables into row ranges `(table, start, end)` for parallel tasks.
fn split_ranges(lens: &[usize], threads: usize) -> Vec<(usize, usize, usize)> {
    let max = lens.iter().copied().max().unwrap_or(0);
    let chunk = max.div_ceil(threads.max(1) * 4).clamp(256, 16_384);
    let mut out = Vec::new();
    for (t, &len) in lens.iter().enumerate() {
        let mut s = 0;
        while s < len {
            let e = (s + chunk).min(len);
            out.push((t, s, e));
            s = e;
        }
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn run_tasks<R: Send>(
    ranges: Vec<(usize, usize, usize)>,
    task: impl Fn((usize, usize, usize)) -> R + Send + Sync,
) -> Vec<R> {
    use rayon::prelude::*;
    ranges.into_par_iter().map(task).collect()
}

#[cfg(target_arch = "wasm32")]
fn run_tasks<R: Send>(
    ranges: Vec<(usize, usize, usize)>,
    task: impl Fn((usize, usize, usize)) -> R + Send + Sync,
) -> Vec<R> {
    ranges.into_iter().map(task).collect()
}

fn thread_count() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    return rayon::current_num_threads();
    #[cfg(target_arch = "wasm32")]
    return 1;
}

type RegisterFn = fn(&mut Registry) -> ComponentId;

/// A query with its cached table matches and change-detection state. Keep it from run to run
/// (a system owns its queries): a kept query matches only tables created since its last run,
/// allocates nothing per serial run, and `changed` compares against its last run.
pub struct QueryState<Q = ()> {
    desc: QueryDesc,
    pending: Vec<(Filter, RegisterFn)>,
    matched: Vec<u32>,
    /// Per matched table: the column index of each term (`ENTITY_COLUMN` for entity terms),
    /// then of each `changed` filter.
    cols: Vec<u32>,
    seen_tables: usize,
    /// Full tick count of the last run; 0 before the first run, which matches every row.
    last_run: u64,
    scratch: Scratch,
    /// The owning system's `parallel` switch, read by [`QueryState::for_each_sys`].
    pub(crate) parallel: bool,
    _q: PhantomData<fn() -> Q>,
}

/// What a serial run hands its per-table callback: the table, its terms (with mark lists when
/// logged), the run's ticks, the query's access list and the chunk buffers.
type SerialFn<'f> = dyn FnMut(&TablePtrs<'_>, &[TermPtr], Run, &[Access], &mut ChunkBufs) + 'f;

impl<Q: QueryData> QueryState<Q> {
    pub(crate) fn new(desc: QueryDesc) -> Result<Self, EcsError> {
        desc.validate()?;
        Ok(QueryState {
            desc,
            pending: Vec::new(),
            matched: Vec::new(),
            cols: Vec::new(),
            seen_tables: 0,
            last_run: 0,
            scratch: Scratch::default(),
            parallel: false,
            _q: PhantomData,
        })
    }

    pub fn desc(&self) -> &QueryDesc {
        &self.desc
    }

    pub fn with<T: Component>(mut self) -> Self {
        self.pending.push((Filter::With, Registry::register::<T>));
        self
    }

    pub fn without<T: Component>(mut self) -> Self {
        self.pending
            .push((Filter::Without, Registry::register::<T>));
        self
    }

    pub fn changed<T: Component>(mut self) -> Self {
        self.pending
            .push((Filter::Changed, Registry::register::<T>));
        self
    }

    /// Resolves filters and matches tables created since the last call.
    fn match_tables(&mut self, registry: &mut Registry) {
        if !self.pending.is_empty() {
            for (kind, reg) in std::mem::take(&mut self.pending) {
                let id = reg(registry);
                match kind {
                    Filter::With => self.desc.with.push(id),
                    Filter::Without => self.desc.without.push(id),
                    Filter::Changed => self.desc.changed.push(id),
                }
            }
            self.matched.clear();
            self.cols.clear();
            self.seen_tables = 0;
        }
        for t in self.seen_tables..registry.tables.len() {
            let table = &registry.tables[t];
            let col = |id: ComponentId| table.column_index(id).map(|c| c as u32);
            if !self.desc.matches(table) {
                continue;
            }
            self.matched.push(t as u32);
            for term in &self.desc.terms {
                self.cols.push(match *term {
                    Access::Entity => ENTITY_COLUMN,
                    Access::Read(id) | Access::Write(id) | Access::WriteMarked(id) => {
                        col(id).unwrap()
                    }
                });
            }
            for &id in &self.desc.changed {
                self.cols.push(col(id).unwrap());
            }
        }
        self.seen_tables = registry.tables.len();
    }

    /// Matches new tables and returns this run's ticks: the Registry's run tick inside a run, a
    /// fresh tick outside one.
    fn prepare(&mut self, registry: &mut Registry) -> Run {
        self.match_tables(registry);
        if registry.guard.is_some() {
            for t in &self.desc.terms {
                match *t {
                    Access::Entity => {}
                    Access::Read(id) => registry.check(Need::ReadComponent(id)),
                    Access::Write(id) | Access::WriteMarked(id) => {
                        registry.check(Need::WriteComponent(id))
                    }
                }
            }
        }
        let this = registry.write_tick();
        let now = registry.ticks();
        let last = if now.saturating_sub(self.last_run) > MAX_TICK_AGE as u64 {
            this.wrapping_sub(MAX_TICK_AGE)
        } else {
            self.last_run as u32
        };
        Run { this, last, now }
    }

    /// Points the run's pointers at every non-empty matched table.
    fn fill(&mut self, registry: &mut Registry, run: Run) {
        let terms = &self.desc.terms;
        let nt = terms.len();
        let stride = nt + self.desc.changed.len();
        let filter = self.last_run != 0;
        let p = &mut self.scratch.ptrs;
        if p.sizes.len() != nt {
            p.sizes.clear();
            p.sizes.extend(terms.iter().map(|t| match *t {
                Access::Entity => size_of::<Entity>(),
                Access::Read(id) | Access::Write(id) | Access::WriteMarked(id) => {
                    registry.component_desc(id).unwrap().size as usize
                }
            }));
        }
        p.logged.clear();
        p.logged.extend(
            terms
                .iter()
                .map(|a| a.writes().is_some_and(|id| registry.is_tracked(id))),
        );
        p.tables.clear();
        p.terms.clear();
        p.changed_ticks.clear();
        p.changed_per_table = if filter { self.desc.changed.len() } else { 0 };
        for (i, &t) in self.matched.iter().enumerate() {
            let table = &mut registry.tables[t as usize];
            if table.len() == 0 {
                continue;
            }
            let cols = &self.cols[i * stride..(i + 1) * stride];
            p.tables.push((t, table.entities.as_ptr(), table.len()));
            for &c in &cols[..nt] {
                let (data, ticks) = if c == ENTITY_COLUMN {
                    (table.entities.as_mut_ptr() as *mut u8, std::ptr::null_mut())
                } else {
                    let col = &mut table.columns[c as usize];
                    (col.ptr_mut(), col.ticks.as_mut_ptr())
                };
                p.terms.push(TermPtr {
                    data,
                    ticks,
                    marks: std::ptr::null_mut(),
                    this_run: run.this,
                });
            }
            if filter {
                for &c in &cols[nt..] {
                    p.changed_ticks
                        .push(table.columns[c as usize].ticks.as_ptr());
                }
            }
        }
    }

    /// Calls `f` for each non-empty matched table in turn, logging the rows it marked after
    /// each table, and remembers this run.
    fn serial(&mut self, registry: &mut Registry, f: &mut SerialFn<'_>) {
        let run = self.prepare(registry);
        self.fill(registry, run);
        let s = &mut self.scratch;
        let any_logged = s.ptrs.logged.contains(&true);
        for k in 0..s.ptrs.tables.len() {
            let p = s.ptrs.table(k);
            if !any_logged {
                f(&p, p.terms, run, &self.desc.terms, &mut s.chunk);
                continue;
            }
            point_marks(p.terms, &s.ptrs.logged, &mut s.marks, &mut s.marked_terms);
            f(&p, &s.marked_terms, run, &self.desc.terms, &mut s.chunk);
            for (rows, access) in s.marks.iter_mut().zip(&self.desc.terms) {
                if let (false, Some(id)) = (rows.is_empty(), access.writes()) {
                    registry.log_marked(p.table, id, rows);
                }
                rows.clear();
            }
        }
        self.last_run = run.now;
    }

    /// Number of matching rows. Does not mark anything changed.
    pub fn count(&mut self, registry: &mut Registry) -> usize {
        let mut n = 0;
        self.serial(registry, &mut |p, _, run, _, _| unsafe {
            p.rows(0, p.len, run.last, |_| n += 1)
        });
        n
    }

    /// Hands each matching row to `f` as `Q::Item`. A `&mut T` term marks a row written when
    /// the body writes through it, so a pass that only reads logs no change; [`Mut`] is how a
    /// body says it wrote. Single-threaded: [`QueryState::for_each_auto`] and
    /// [`QueryState::for_each_sys`] choose this or [`QueryState::par_for_each`] and mark the
    /// same rows either way.
    pub fn for_each(&mut self, registry: &mut Registry, mut f: impl for<'a> FnMut(Q::Item<'a>)) {
        self.serial(registry, &mut |p, terms, run, _, _| {
            let fetch = Q::fetch(&mut terms.iter());
            // SAFETY: single-threaded, rows in bounds, access validated at construction.
            unsafe { p.rows(0, p.len, run.last, |row| f(Q::item(fetch, row))) };
        });
    }

    /// Hands each run of consecutive matching rows to `f` as slices, one per term.
    ///
    /// Every row handed out in a `&mut [T]` slice counts as written, whether or not `f` writes:
    /// the slice is the write. A body that only reads should use [`QueryState::for_each`], which
    /// logs nothing for it.
    pub fn for_each_chunk(
        &mut self,
        registry: &mut Registry,
        mut f: impl for<'a> FnMut(Q::Slice<'a>),
    ) {
        self.serial(registry, &mut |p, terms, run, access, _| {
            let fetch = Q::fetch(&mut terms.iter());
            // SAFETY: single-threaded, spans in bounds, access validated at construction.
            unsafe {
                p.spans(0, p.len, run.last, |s, e| {
                    f(Q::slice(fetch, s, e - s));
                    stamp_span(access, terms, s, e, run.this, &[]);
                })
            };
        });
    }

    /// Whether `for_each_auto` runs on threads: there is more than one, and the matched tables
    /// hold enough rows to gain from them.
    pub fn wants_threads(&mut self, registry: &mut Registry) -> bool {
        if thread_count() <= 1 {
            return false;
        }
        self.match_tables(registry);
        let tables = self.matched.iter();
        tables
            .map(|&t| registry.tables[t as usize].len())
            .sum::<usize>()
            >= PAR_MIN_ROWS
    }

    /// Runs `par_for_each` when the matched tables hold enough rows to gain from threads, and
    /// `for_each` otherwise; both write and log the same rows in the same order. The marking is
    /// [`QueryState::for_each`]'s: a `&mut T` counts only the rows the body writes.
    pub fn for_each_auto(
        &mut self,
        registry: &mut Registry,
        f: impl for<'a> Fn(Q::Item<'a>) + Send + Sync,
    ) {
        if self.wants_threads(registry) {
            self.par_for_each(registry, f);
        } else {
            self.for_each(registry, f);
        }
    }

    /// The iteration form for system bodies: with the system's `parallel` switch on it runs as
    /// [`QueryState::for_each_auto`], with it off (and outside a schedule) as `for_each`. Both
    /// write and log the same rows in the same order, and neither logs a row the body only read.
    pub fn for_each_sys(
        &mut self,
        registry: &mut Registry,
        f: impl for<'a> Fn(Q::Item<'a>) + Send + Sync,
    ) {
        if self.parallel {
            self.for_each_auto(registry, f);
        } else {
            self.for_each(registry, f);
        }
    }

    /// [`QueryState::for_each_sys`] with a command buffer: a serial run fills one buffer, a
    /// parallel run one per row range; they are applied in row order after the pass, so the
    /// results do not depend on the switch or the thread count.
    pub fn for_each_sys_with_commands(
        &mut self,
        registry: &mut Registry,
        f: impl for<'a> Fn(&mut Commands, Q::Item<'a>) + Send + Sync,
    ) {
        if self.parallel && self.wants_threads(registry) {
            return self.par_for_each_with_commands(registry, f);
        }
        let mut cmds = registry.commands();
        self.for_each(registry, |item| f(&mut cmds, item));
        cmds.apply(registry);
    }

    /// Logs the rows each range marked, in range order, and remembers this run.
    fn finish(&mut self, registry: &mut Registry, run: Run, marks: Vec<(u32, Marks)>) {
        for (table, per_term) in marks {
            for (rows, access) in per_term.iter().zip(&self.desc.terms) {
                if let (false, Some(id)) = (rows.is_empty(), access.writes()) {
                    registry.log_marked(table, id, rows);
                }
            }
        }
        self.last_run = run.now;
    }

    /// Runs `task` over row ranges in parallel; results come back in range order.
    fn par_run<R: Send>(
        &mut self,
        registry: &mut Registry,
        task: impl Fn(&TablePtrs<'_>, usize, usize, Run, &[TermPtr]) -> R + Send + Sync,
    ) -> Vec<R> {
        let run = self.prepare(registry);
        self.fill(registry, run);
        let ptrs = &self.scratch.ptrs;
        let logged = &ptrs.logged;
        let any_logged = logged.contains(&true);
        let tables: Vec<TablePtrs> = (0..ptrs.tables.len()).map(|k| ptrs.table(k)).collect();
        let lens: Vec<usize> = tables.iter().map(|p| p.len).collect();
        let out = run_tasks(split_ranges(&lens, thread_count()), |(t, s, e)| {
            let p = &tables[t];
            if !any_logged {
                return (task(p, s, e, run, p.terms), None);
            }
            let (mut marks, mut terms) = (Vec::new(), Vec::new());
            point_marks(p.terms, logged, &mut marks, &mut terms);
            let r = task(p, s, e, run, &terms);
            (r, Some((p.table, marks)))
        });
        let (out, marks): (Vec<R>, Vec<_>) = out.into_iter().unzip();
        self.finish(registry, run, marks.into_iter().flatten().collect());
        out
    }

    /// [`QueryState::for_each`] over parallel row ranges: the same items and the same marking,
    /// with the body required to be `Send + Sync` and the row order not observable.
    pub fn par_for_each(
        &mut self,
        registry: &mut Registry,
        f: impl for<'a> Fn(Q::Item<'a>) + Send + Sync,
    ) {
        self.par_run(registry, |p, s, e, run, terms| {
            let fetch = Q::fetch(&mut terms.iter());
            // SAFETY: ranges are disjoint, so items handed to different tasks never alias.
            unsafe { p.rows(s, e, run.last, |row| f(Q::item(fetch, row))) };
        });
    }

    /// Like `par_for_each`, with a per-range command buffer applied afterwards in row order.
    pub fn par_for_each_with_commands(
        &mut self,
        registry: &mut Registry,
        f: impl for<'a> Fn(&mut Commands, Q::Item<'a>) + Send + Sync,
    ) {
        let buffers = self.par_run(registry, |p, s, e, run, terms| {
            let mut cmds = Commands::new(None);
            let fetch = Q::fetch(&mut terms.iter());
            unsafe { p.rows(s, e, run.last, |row| f(&mut cmds, Q::item(fetch, row))) };
            cmds
        });
        Commands::apply_all(buffers, registry);
    }

    /// Hands each run of consecutive matching rows to `f` as a [`RawChunk`], with the entities
    /// in row order and a pointer per term. A term the query declares as written marks its whole
    /// span; a term declared write-marked marks only the rows [`RawChunk::mark_changed`] named.
    pub fn for_each_chunk_raw(&mut self, registry: &mut Registry, mut f: impl FnMut(RawChunk<'_>)) {
        self.serial(registry, &mut |p, terms, run, access, bufs| unsafe {
            p.raw_chunks(0, p.len, run, access, terms, bufs, &mut f)
        });
    }

    /// [`QueryState::for_each_chunk_raw`] over parallel row ranges, with the same marking rules.
    pub fn par_for_each_chunk_raw(
        &mut self,
        registry: &mut Registry,
        f: impl Fn(RawChunk<'_>) + Send + Sync,
    ) {
        let access = self.desc.terms.clone();
        self.par_run(registry, |p, s, e, run, terms| unsafe {
            p.raw_chunks(s, e, run, &access, terms, &mut ChunkBufs::default(), &f)
        });
    }

    /// Like `par_for_each_chunk_raw`, with a per-range command buffer applied afterwards in row order.
    pub fn par_for_each_chunk_with_commands(
        &mut self,
        registry: &mut Registry,
        f: impl Fn(&mut Commands, RawChunk<'_>) + Send + Sync,
    ) {
        let buffers = self.par_chunk_commands(registry, f);
        Commands::apply_all(buffers, registry);
    }

    /// Like `par_for_each_chunk_with_commands`, returning the per-range buffers in row order
    /// instead of applying them, so a caller whose run failed can drop them.
    pub fn par_chunk_commands(
        &mut self,
        registry: &mut Registry,
        f: impl Fn(&mut Commands, RawChunk<'_>) + Send + Sync,
    ) -> Vec<Commands> {
        let access = self.desc.terms.clone();
        self.par_run(registry, |p, s, e, run, terms| {
            let mut cmds = Commands::new(None);
            let mut bufs = ChunkBufs::default();
            unsafe { p.raw_chunks(s, e, run, &access, terms, &mut bufs, |c| f(&mut cmds, c)) };
            cmds
        })
    }
}

impl QueryState<()> {
    /// The same query handing out `Q`'s items; `Q`'s terms must be the query's terms.
    pub(crate) fn typed<Q: QueryData>(self) -> QueryState<Q> {
        QueryState {
            desc: self.desc,
            pending: self.pending,
            matched: self.matched,
            cols: self.cols,
            seen_tables: self.seen_tables,
            last_run: self.last_run,
            scratch: self.scratch,
            parallel: self.parallel,
            _q: PhantomData,
        }
    }
}

impl Registry {
    /// The entities with every named component, using the usual prefab and disabled filters.
    pub fn entities_with(
        &self,
        with: Vec<ComponentId>,
    ) -> Result<impl Iterator<Item = Entity> + '_, EcsError> {
        for &id in &with {
            if self.component_desc(id).is_none() {
                return Err(EcsError::UnknownComponent(id));
            }
            self.check(Need::ReadComponent(id));
        }
        let desc = QueryDesc {
            with,
            ..QueryDesc::default()
        };
        Ok(self
            .tables
            .iter()
            .filter(move |table| desc.matches(table))
            .flat_map(|table| table.entities.iter().copied()))
    }

    /// Builds a typed query. Panics if the terms alias (e.g. `(&mut T, &T)`).
    pub fn query<Q: QueryData>(&mut self) -> QueryState<Q> {
        let mut terms = Vec::new();
        Q::terms(self, &mut terms);
        let desc = QueryDesc {
            terms,
            ..Default::default()
        };
        self.check_writes(&desc)
            .and_then(|()| QueryState::new(desc))
            .unwrap_or_else(|e| panic!("invalid query: {e}"))
    }

    /// Builds a query from a runtime description (C ABI, hot modules, scripts).
    pub fn query_dynamic(&mut self, desc: QueryDesc) -> Result<QueryState<()>, EcsError> {
        let known = |id: &ComponentId| self.component_desc(*id).is_some();
        if let Some(id) = desc
            .required()
            .chain(desc.without.iter().copied())
            .find(|id| !known(id))
        {
            return Err(EcsError::UnknownComponent(id));
        }
        self.check_writes(&desc)?;
        QueryState::new(desc)
    }

    /// Refuses write terms on managed components, which only core APIs change.
    fn check_writes(&self, desc: &QueryDesc) -> Result<(), EcsError> {
        for id in desc.terms.iter().filter_map(|t| t.writes()) {
            let c = self
                .component_desc(id)
                .ok_or(EcsError::UnknownComponent(id))?;
            if c.flags.contains(ComponentFlags::MANAGED) {
                return Err(EcsError::ManagedWrite(c.name.clone()));
            }
        }
        Ok(())
    }
}
