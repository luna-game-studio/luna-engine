use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use crate::world::MAX_TICK_AGE;
use crate::{Commands, Component, ComponentId, EcsError, Entity, World};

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
/// `terms` must push exactly one access per term `fetch` consumes, and `item` must only
/// create references the access allows.
pub unsafe trait QueryData {
    type Item<'a>;
    type Fetch: Copy;
    fn terms(world: &mut World, out: &mut Vec<Access>);
    fn fetch(terms: &mut std::slice::Iter<'_, TermPtr>) -> Self::Fetch;
    /// # Safety
    /// `row` must be in bounds of the table the fetch was built from.
    unsafe fn item<'a>(fetch: Self::Fetch, row: usize) -> Self::Item<'a>;
}

unsafe impl QueryData for Entity {
    type Item<'a> = Entity;
    type Fetch = *const Entity;
    fn terms(_: &mut World, out: &mut Vec<Access>) {
        out.push(Access::Entity);
    }
    fn fetch(terms: &mut std::slice::Iter<'_, TermPtr>) -> Self::Fetch {
        terms.next().unwrap().data as *const Entity
    }
    unsafe fn item<'a>(f: Self::Fetch, row: usize) -> Self::Item<'a> {
        unsafe { *f.add(row) }
    }
}

unsafe impl<T: Component> QueryData for &T {
    type Item<'a> = &'a T;
    type Fetch = *const T;
    fn terms(world: &mut World, out: &mut Vec<Access>) {
        out.push(Access::Read(world.register::<T>()));
    }
    fn fetch(terms: &mut std::slice::Iter<'_, TermPtr>) -> Self::Fetch {
        terms.next().unwrap().data as *const T
    }
    unsafe fn item<'a>(f: Self::Fetch, row: usize) -> &'a T {
        unsafe { &*f.add(row) }
    }
}

unsafe impl<T: Component> QueryData for &mut T {
    type Item<'a> = Mut<'a, T>;
    type Fetch = TermPtr;
    fn terms(world: &mut World, out: &mut Vec<Access>) {
        out.push(Access::Write(world.register::<T>()));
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
}

unsafe impl QueryData for () {
    type Item<'a> = ();
    type Fetch = ();
    fn terms(_: &mut World, _: &mut Vec<Access>) {}
    fn fetch(_: &mut std::slice::Iter<'_, TermPtr>) {}
    unsafe fn item<'a>(_: (), _: usize) -> Self::Item<'a> {}
}

macro_rules! impl_query_tuple {
    ($($q:ident $i:tt),*) => {
        unsafe impl<$($q: QueryData),*> QueryData for ($($q,)*) {
            type Item<'a> = ($($q::Item<'a>,)*);
            type Fetch = ($($q::Fetch,)*);
            fn terms(world: &mut World, out: &mut Vec<Access>) {
                $($q::terms(world, out);)*
            }
            fn fetch(terms: &mut std::slice::Iter<'_, TermPtr>) -> Self::Fetch {
                ($($q::fetch(terms),)*)
            }
            unsafe fn item<'a>(f: Self::Fetch, row: usize) -> Self::Item<'a> {
                unsafe { ($($q::item(f.$i, row),)*) }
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

/// Raw pointers into one matched table, valid for the duration of one query run.
struct TablePtrs {
    table: u32,
    entities: *const Entity,
    terms: Vec<TermPtr>,
    sizes: Vec<usize>,
    changed_ticks: Vec<*const u32>,
    len: usize,
}

// SAFETY: tasks only touch disjoint row ranges of these pointers while the World is borrowed
// mutably by the query run.
unsafe impl Send for TablePtrs {}
unsafe impl Sync for TablePtrs {}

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

impl TablePtrs {
    /// The terms, pointing logged write terms at a fresh mark list each in `marks`.
    fn with_marks(&self, logged: &[bool], marks: &mut Marks) -> Vec<TermPtr> {
        *marks = vec![Vec::new(); self.terms.len()];
        let base = marks.as_mut_ptr();
        let mut terms = self.terms.clone();
        for (i, t) in terms.iter_mut().enumerate() {
            if logged[i] {
                t.marks = base.wrapping_add(i);
            }
        }
        terms
    }

    /// Calls `f` for each row in `start..end` passing the changed filters.
    ///
    /// # Safety
    /// Rows `start..end` must be in bounds and not visited concurrently by another call.
    unsafe fn rows(&self, start: usize, end: usize, last_run: u32, mut f: impl FnMut(usize)) {
        for row in start..end {
            if !self
                .changed_ticks
                .iter()
                .all(|t| is_newer(unsafe { *t.add(row) }, last_run))
            {
                continue;
            }
            f(row);
        }
    }

    /// Calls `f` with each run of consecutive matching rows in `start..end`, then stamps the
    /// rows of `Write` terms and the marked rows of `WriteMarked` terms.
    ///
    /// # Safety
    /// As for [`TablePtrs::rows`]; `terms` comes from [`TablePtrs::with_marks`].
    unsafe fn chunks(
        &self,
        start: usize,
        end: usize,
        run: Run,
        access: &[Access],
        terms: &[TermPtr],
        mut f: impl FnMut(RawChunk<'_>),
    ) {
        let marked = access
            .iter()
            .any(|a| matches!(a, Access::WriteMarked(_)));
        let mut emit = |s: usize, e: usize| {
            let columns: Vec<*mut u8> = terms
                .iter()
                .zip(&self.sizes)
                .map(|(t, size)| t.data.wrapping_add(s * size))
                .collect();
            let mut mask = if marked { vec![0u8; e - s] } else { vec![] };
            // SAFETY: the entity pointer covers every row of the table.
            let entities = unsafe { std::slice::from_raw_parts(self.entities.add(s), e - s) };
            f(RawChunk {
                entities,
                columns: &columns,
                len: e - s,
                marks: if marked {
                    mask.as_mut_ptr()
                } else {
                    std::ptr::null_mut()
                },
            });
            for (a, t) in access.iter().zip(terms) {
                for row in s..e {
                    let hit = match a {
                        Access::Write(_) => true,
                        Access::WriteMarked(_) => mask[row - s] != 0,
                        _ => break,
                    };
                    if hit {
                        // SAFETY: the row is in this range; marks belong to this range.
                        unsafe { stamp(t.ticks, row, run.this, t.marks) };
                    }
                }
            }
        };
        let mut span: Option<(usize, usize)> = None;
        unsafe {
            self.rows(start, end, run.last, |row| {
                span = match span {
                    Some((s, last)) if last + 1 == row => Some((s, row)),
                    Some((s, last)) => {
                        emit(s, last + 1);
                        Some((row, row))
                    }
                    None => Some((row, row)),
                }
            });
        }
        if let Some((s, last)) = span {
            emit(s, last + 1);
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

type RegisterFn = fn(&mut World) -> ComponentId;

/// A query with its cached table matches and change-detection state.
pub struct QueryState<Q = ()> {
    desc: QueryDesc,
    pending: Vec<(Filter, RegisterFn)>,
    matched: Vec<u32>,
    seen_tables: usize,
    /// Full tick count of the last run; 0 before the first run, which matches every row.
    last_run: u64,
    _q: PhantomData<fn() -> Q>,
}

impl<Q: QueryData> QueryState<Q> {
    pub(crate) fn new(desc: QueryDesc) -> Result<Self, EcsError> {
        desc.validate()?;
        Ok(QueryState {
            desc,
            pending: Vec::new(),
            matched: Vec::new(),
            seen_tables: 0,
            last_run: 0,
            _q: PhantomData,
        })
    }

    pub fn desc(&self) -> &QueryDesc {
        &self.desc
    }

    pub fn with<T: Component>(mut self) -> Self {
        self.pending.push((Filter::With, World::register::<T>));
        self
    }

    pub fn without<T: Component>(mut self) -> Self {
        self.pending.push((Filter::Without, World::register::<T>));
        self
    }

    pub fn changed<T: Component>(mut self) -> Self {
        self.pending.push((Filter::Changed, World::register::<T>));
        self
    }

    /// Resolves filters, matches new tables and returns this run's ticks: the World's run tick
    /// inside a run, a fresh tick outside one.
    fn prepare(&mut self, world: &mut World) -> Run {
        if !self.pending.is_empty() {
            for (kind, reg) in std::mem::take(&mut self.pending) {
                let id = reg(world);
                match kind {
                    Filter::With => self.desc.with.push(id),
                    Filter::Without => self.desc.without.push(id),
                    Filter::Changed => self.desc.changed.push(id),
                }
            }
            self.matched.clear();
            self.seen_tables = 0;
        }
        for t in self.seen_tables..world.tables.len() {
            let ids = &world.tables[t].ids;
            let has = |id: ComponentId| ids.binary_search(&id).is_ok();
            if self.desc.required().all(has) && !self.desc.without.iter().any(|&id| has(id)) {
                self.matched.push(t as u32);
            }
        }
        self.seen_tables = world.tables.len();
        let this = world.write_tick();
        let now = world.ticks();
        let last = if now.saturating_sub(self.last_run) > MAX_TICK_AGE as u64 {
            this.wrapping_sub(MAX_TICK_AGE)
        } else {
            self.last_run as u32
        };
        Run { this, last, now }
    }

    /// Which terms write a component whose changes are logged.
    fn logged(&self, world: &World) -> Vec<bool> {
        let logged = |a: &Access| a.writes().is_some_and(|id| world.is_tracked(id));
        self.desc.terms.iter().map(logged).collect()
    }

    /// Logs the rows each range marked, in range order, and remembers this run.
    fn finish(&mut self, world: &mut World, run: Run, marks: Vec<(u32, Marks)>) {
        for (table, per_term) in marks {
            for (rows, access) in per_term.iter().zip(&self.desc.terms) {
                if let (false, Some(id)) = (rows.is_empty(), access.writes()) {
                    world.log_marked(table, id, rows);
                }
            }
        }
        self.last_run = run.now;
    }

    fn table_ptrs(&self, world: &mut World, run: Run) -> Vec<TablePtrs> {
        let desc = &self.desc;
        let filter = self.last_run != 0;
        self.matched
            .iter()
            .map(|&t| {
                let table = &mut world.tables[t as usize];
                let mut p = TablePtrs {
                    table: t,
                    entities: table.entities.as_ptr(),
                    terms: Vec::new(),
                    sizes: Vec::new(),
                    changed_ticks: Vec::new(),
                    len: table.len(),
                };
                for term in &desc.terms {
                    let (data, ticks, size) = match *term {
                        Access::Entity => (
                            table.entities.as_mut_ptr() as *mut u8,
                            std::ptr::null_mut(),
                            size_of::<Entity>(),
                        ),
                        Access::Read(id) | Access::Write(id) | Access::WriteMarked(id) => {
                            let ci = table.column_index(id).unwrap();
                            let col = &mut table.columns[ci];
                            (col.ptr_mut(), col.ticks.as_mut_ptr(), col.size())
                        }
                    };
                    p.terms.push(TermPtr {
                        data,
                        ticks,
                        marks: std::ptr::null_mut(),
                        this_run: run.this,
                    });
                    p.sizes.push(size);
                }
                if filter {
                    for &id in &desc.changed {
                        let i = table.column_index(id).unwrap();
                        p.changed_ticks.push(table.columns[i].ticks.as_ptr());
                    }
                }
                p
            })
            .collect()
    }

    /// Number of matching rows. Does not mark anything changed.
    pub fn count(&mut self, world: &mut World) -> usize {
        let run = self.prepare(world);
        let mut n = 0;
        for p in self.table_ptrs(world, run) {
            unsafe { p.rows(0, p.len, run.last, |_| n += 1) };
        }
        self.finish(world, run, Vec::new());
        n
    }

    pub fn for_each(&mut self, world: &mut World, mut f: impl for<'a> FnMut(Q::Item<'a>)) {
        let run = self.prepare(world);
        let logged = self.logged(world);
        let any_logged = logged.contains(&true);
        let mut all_marks = Vec::new();
        for p in self.table_ptrs(world, run) {
            let mut marks = Vec::new();
            let fetch = if any_logged {
                Q::fetch(&mut p.with_marks(&logged, &mut marks).iter())
            } else {
                Q::fetch(&mut p.terms.iter())
            };
            // SAFETY: single-threaded, rows in bounds, access validated at construction.
            unsafe { p.rows(0, p.len, run.last, |row| f(Q::item(fetch, row))) };
            if any_logged {
                all_marks.push((p.table, marks));
            }
        }
        self.finish(world, run, all_marks);
    }

    /// Runs `task` over row ranges in parallel; results come back in range order.
    fn par_run<R: Send>(
        &mut self,
        world: &mut World,
        task: impl Fn(&TablePtrs, usize, usize, Run, &[TermPtr]) -> R + Send + Sync,
    ) -> Vec<R> {
        let run = self.prepare(world);
        let logged = self.logged(world);
        let any_logged = logged.contains(&true);
        let tables = self.table_ptrs(world, run);
        let lens: Vec<usize> = tables.iter().map(|p| p.len).collect();
        let out = run_tasks(split_ranges(&lens, thread_count()), |(t, s, e)| {
            let p = &tables[t];
            if !any_logged {
                return (task(p, s, e, run, &p.terms), None);
            }
            let mut marks = Vec::new();
            let r = task(p, s, e, run, &p.with_marks(&logged, &mut marks));
            (r, Some((p.table, marks)))
        });
        let (out, marks): (Vec<R>, Vec<_>) = out.into_iter().unzip();
        self.finish(world, run, marks.into_iter().flatten().collect());
        out
    }

    /// Processes matching rows in parallel row ranges.
    pub fn par_for_each(
        &mut self,
        world: &mut World,
        f: impl for<'a> Fn(Q::Item<'a>) + Send + Sync,
    ) {
        self.par_run(world, |p, s, e, run, terms| {
            let fetch = Q::fetch(&mut terms.iter());
            // SAFETY: ranges are disjoint, so items handed to different tasks never alias.
            unsafe { p.rows(s, e, run.last, |row| f(Q::item(fetch, row))) };
        });
    }

    /// Like `par_for_each`, with a per-range command buffer applied afterwards in row order.
    pub fn par_for_each_with_commands(
        &mut self,
        world: &mut World,
        f: impl for<'a> Fn(&mut Commands, Q::Item<'a>) + Send + Sync,
    ) {
        let alloc = world.commands().allocator();
        let buffers = self.par_run(world, |p, s, e, run, terms| {
            let mut cmds = Commands::new(alloc.clone());
            let fetch = Q::fetch(&mut terms.iter());
            unsafe { p.rows(s, e, run.last, |row| f(&mut cmds, Q::item(fetch, row))) };
            cmds
        });
        for cmds in buffers {
            cmds.apply(world);
        }
    }

    pub fn for_each_chunk_raw(&mut self, world: &mut World, mut f: impl FnMut(RawChunk<'_>)) {
        let run = self.prepare(world);
        let logged = self.logged(world);
        let any_logged = logged.contains(&true);
        let mut all_marks = Vec::new();
        for p in self.table_ptrs(world, run) {
            if !any_logged {
                unsafe { p.chunks(0, p.len, run, &self.desc.terms, &p.terms, &mut f) };
                continue;
            }
            let mut marks = Vec::new();
            let terms = p.with_marks(&logged, &mut marks);
            unsafe { p.chunks(0, p.len, run, &self.desc.terms, &terms, &mut f) };
            all_marks.push((p.table, marks));
        }
        self.finish(world, run, all_marks);
    }

    pub fn par_for_each_chunk_raw(
        &mut self,
        world: &mut World,
        f: impl Fn(RawChunk<'_>) + Send + Sync,
    ) {
        let access = self.desc.terms.clone();
        self.par_run(world, |p, s, e, run, terms| unsafe {
            p.chunks(s, e, run, &access, terms, &f)
        });
    }

    /// Like `par_for_each_chunk_raw`, with a per-range command buffer applied afterwards in row order.
    pub fn par_for_each_chunk_with_commands(
        &mut self,
        world: &mut World,
        f: impl Fn(&mut Commands, RawChunk<'_>) + Send + Sync,
    ) {
        let alloc = world.commands().allocator();
        let access = self.desc.terms.clone();
        let buffers = self.par_run(world, |p, s, e, run, terms| {
            let mut cmds = Commands::new(alloc.clone());
            unsafe { p.chunks(s, e, run, &access, terms, |c| f(&mut cmds, c)) };
            cmds
        });
        for cmds in buffers {
            cmds.apply(world);
        }
    }
}

impl World {
    /// Builds a typed query. Panics if the terms alias (e.g. `(&mut T, &T)`).
    pub fn query<Q: QueryData>(&mut self) -> QueryState<Q> {
        let mut terms = Vec::new();
        Q::terms(self, &mut terms);
        QueryState::new(QueryDesc {
            terms,
            ..Default::default()
        })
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
        QueryState::new(desc)
    }
}
