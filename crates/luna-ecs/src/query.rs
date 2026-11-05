use std::marker::PhantomData;

use crate::{Commands, Component, ComponentId, EcsError, Entity, World};

/// One term of a query: what a row hands to the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Entity,
    Read(ComponentId),
    Write(ComponentId),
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
            if let Access::Write(id) = t {
                let clash = self.terms.iter().enumerate().any(|(j, o)| {
                    j != i && matches!(o, Access::Read(x) | Access::Write(x) if x == id)
                });
                if clash {
                    return Err(EcsError::AccessConflict(*id));
                }
            }
        }
        Ok(())
    }

    fn required(&self) -> impl Iterator<Item = ComponentId> + '_ {
        let terms = self.terms.iter().filter_map(|t| match t {
            Access::Read(id) | Access::Write(id) => Some(*id),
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
}

/// Typed query terms: `Entity`, `&T`, `&mut T` and tuples of them.
///
/// # Safety
/// `terms` must push exactly one access per pointer `fetch` consumes, and `item` must only
/// create references the access allows.
pub unsafe trait QueryData {
    type Item<'a>;
    type Fetch: Copy;
    fn terms(world: &mut World, out: &mut Vec<Access>);
    fn fetch(ptrs: &mut std::slice::Iter<'_, *mut u8>) -> Self::Fetch;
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
    fn fetch(ptrs: &mut std::slice::Iter<'_, *mut u8>) -> Self::Fetch {
        *ptrs.next().unwrap() as *const Entity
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
    fn fetch(ptrs: &mut std::slice::Iter<'_, *mut u8>) -> Self::Fetch {
        *ptrs.next().unwrap() as *const T
    }
    unsafe fn item<'a>(f: Self::Fetch, row: usize) -> &'a T {
        unsafe { &*f.add(row) }
    }
}

unsafe impl<T: Component> QueryData for &mut T {
    type Item<'a> = &'a mut T;
    type Fetch = *mut T;
    fn terms(world: &mut World, out: &mut Vec<Access>) {
        out.push(Access::Write(world.register::<T>()));
    }
    fn fetch(ptrs: &mut std::slice::Iter<'_, *mut u8>) -> Self::Fetch {
        *ptrs.next().unwrap() as *mut T
    }
    unsafe fn item<'a>(f: Self::Fetch, row: usize) -> &'a mut T {
        unsafe { &mut *f.add(row) }
    }
}

unsafe impl QueryData for () {
    type Item<'a> = ();
    type Fetch = ();
    fn terms(_: &mut World, _: &mut Vec<Access>) {}
    fn fetch(_: &mut std::slice::Iter<'_, *mut u8>) {}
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
            fn fetch(ptrs: &mut std::slice::Iter<'_, *mut u8>) -> Self::Fetch {
                ($($q::fetch(ptrs),)*)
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

/// Raw pointers into one matched table, valid for the duration of one query run.
struct TablePtrs {
    entities: *const Entity,
    cols: Vec<*mut u8>,
    sizes: Vec<usize>,
    write_ticks: Vec<*mut u32>,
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

impl TablePtrs {
    /// Calls `f` for each row in `start..end` passing the changed filters; stamps writes with
    /// `stamp` unless it is `None`.
    ///
    /// # Safety
    /// Rows `start..end` must be in bounds and not visited concurrently by another call.
    unsafe fn rows(
        &self,
        start: usize,
        end: usize,
        last_run: u32,
        stamp: Option<u32>,
        mut f: impl FnMut(usize),
    ) {
        for row in start..end {
            if !self
                .changed_ticks
                .iter()
                .all(|t| is_newer(unsafe { *t.add(row) }, last_run))
            {
                continue;
            }
            if let Some(tick) = stamp {
                for w in &self.write_ticks {
                    unsafe { *w.add(row) = tick };
                }
            }
            f(row);
        }
    }

    /// Calls `f` with each run of consecutive matching rows in `start..end`.
    ///
    /// # Safety
    /// As for [`TablePtrs::rows`].
    unsafe fn chunks(
        &self,
        start: usize,
        end: usize,
        last_run: u32,
        stamp: u32,
        mut f: impl FnMut(RawChunk<'_>),
    ) {
        let mut emit = |s: usize, e: usize| {
            let columns: Vec<*mut u8> = self
                .cols
                .iter()
                .zip(&self.sizes)
                .map(|(c, size)| c.wrapping_add(s * size))
                .collect();
            // SAFETY: the entity pointer covers every row of the table.
            let entities = unsafe { std::slice::from_raw_parts(self.entities.add(s), e - s) };
            f(RawChunk {
                entities,
                columns: &columns,
                len: e - s,
            });
        };
        let mut run: Option<(usize, usize)> = None;
        unsafe {
            self.rows(start, end, last_run, Some(stamp), |row| {
                run = match run {
                    Some((s, last)) if last + 1 == row => Some((s, row)),
                    Some((s, last)) => {
                        emit(s, last + 1);
                        Some((row, row))
                    }
                    None => Some((row, row)),
                }
            });
        }
        if let Some((s, last)) = run {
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
    last_run: u32,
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

    /// Resolves filters, matches new tables and returns this run's tick.
    fn prepare(&mut self, world: &mut World) -> u32 {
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
        world.next_tick()
    }

    /// Hands the rows this run stamped to the change logs of the components it writes.
    fn log_writes(&self, world: &mut World, this_run: u32) {
        let written: Vec<ComponentId> = self
            .desc
            .terms
            .iter()
            .filter_map(|t| match t {
                Access::Write(id) => Some(*id),
                _ => None,
            })
            .collect();
        if !written.is_empty() {
            world.log_stamped(&self.matched, &written, this_run);
        }
    }

    fn table_ptrs(&self, world: &mut World) -> Vec<TablePtrs> {
        let desc = &self.desc;
        self.matched
            .iter()
            .map(|&t| {
                let table = &mut world.tables[t as usize];
                let mut p = TablePtrs {
                    entities: table.entities.as_ptr(),
                    cols: Vec::new(),
                    sizes: Vec::new(),
                    write_ticks: Vec::new(),
                    changed_ticks: Vec::new(),
                    len: table.len(),
                };
                for term in &desc.terms {
                    match *term {
                        Access::Entity => {
                            p.cols.push(table.entities.as_mut_ptr() as *mut u8);
                            p.sizes.push(size_of::<Entity>());
                        }
                        Access::Read(id) | Access::Write(id) => {
                            let ci = table.column_index(id).unwrap();
                            let col = &mut table.columns[ci];
                            p.cols.push(col.ptr_mut());
                            p.sizes.push(col.size());
                            if matches!(term, Access::Write(_)) {
                                p.write_ticks.push(col.ticks.as_mut_ptr());
                            }
                        }
                    }
                }
                for &id in &desc.changed {
                    let i = table.column_index(id).unwrap();
                    p.changed_ticks.push(table.columns[i].ticks.as_ptr());
                }
                p
            })
            .collect()
    }

    /// Number of matching rows. Does not mark anything changed.
    pub fn count(&mut self, world: &mut World) -> usize {
        let this_run = self.prepare(world);
        let mut n = 0;
        for p in self.table_ptrs(world) {
            unsafe { p.rows(0, p.len, self.last_run, None, |_| n += 1) };
        }
        self.last_run = this_run;
        n
    }

    pub fn for_each(&mut self, world: &mut World, mut f: impl for<'a> FnMut(Q::Item<'a>)) {
        let this_run = self.prepare(world);
        for p in self.table_ptrs(world) {
            let fetch = Q::fetch(&mut p.cols.iter());
            // SAFETY: single-threaded, rows in bounds, access validated at construction.
            unsafe {
                p.rows(0, p.len, self.last_run, Some(this_run), |row| {
                    f(Q::item(fetch, row))
                })
            };
        }
        self.log_writes(world, this_run);
        self.last_run = this_run;
    }

    /// Runs `task` over row ranges in parallel; results come back in range order.
    fn par_run<R: Send>(
        &mut self,
        world: &mut World,
        task: impl Fn(&TablePtrs, usize, usize, u32, u32) -> R + Send + Sync,
    ) -> Vec<R> {
        let this_run = self.prepare(world);
        let tables = self.table_ptrs(world);
        let lens: Vec<usize> = tables.iter().map(|p| p.len).collect();
        let last_run = self.last_run;
        let out = run_tasks(split_ranges(&lens, thread_count()), |(t, s, e)| {
            task(&tables[t], s, e, last_run, this_run)
        });
        self.log_writes(world, this_run);
        self.last_run = this_run;
        out
    }

    /// Processes matching rows in parallel row ranges.
    pub fn par_for_each(
        &mut self,
        world: &mut World,
        f: impl for<'a> Fn(Q::Item<'a>) + Send + Sync,
    ) {
        self.par_run(world, |p, s, e, last, this| {
            let fetch = Q::fetch(&mut p.cols.iter());
            // SAFETY: ranges are disjoint, so items handed to different tasks never alias.
            unsafe { p.rows(s, e, last, Some(this), |row| f(Q::item(fetch, row))) };
        });
    }

    /// Like `par_for_each`, with a per-range command buffer applied afterwards in row order.
    pub fn par_for_each_with_commands(
        &mut self,
        world: &mut World,
        f: impl for<'a> Fn(&mut Commands, Q::Item<'a>) + Send + Sync,
    ) {
        let alloc = world.commands().allocator();
        let buffers = self.par_run(world, |p, s, e, last, this| {
            let mut cmds = Commands::new(alloc.clone());
            let fetch = Q::fetch(&mut p.cols.iter());
            unsafe {
                p.rows(s, e, last, Some(this), |row| {
                    f(&mut cmds, Q::item(fetch, row))
                })
            };
            cmds
        });
        for cmds in buffers {
            cmds.apply(world);
        }
    }

    pub fn for_each_chunk_raw(&mut self, world: &mut World, mut f: impl FnMut(RawChunk<'_>)) {
        let this_run = self.prepare(world);
        for p in self.table_ptrs(world) {
            unsafe { p.chunks(0, p.len, self.last_run, this_run, &mut f) };
        }
        self.log_writes(world, this_run);
        self.last_run = this_run;
    }

    pub fn par_for_each_chunk_raw(
        &mut self,
        world: &mut World,
        f: impl Fn(RawChunk<'_>) + Send + Sync,
    ) {
        self.par_run(world, |p, s, e, last, this| unsafe {
            p.chunks(s, e, last, this, &f)
        });
    }

    /// Like `par_for_each_chunk_raw`, with a per-range command buffer applied afterwards in row order.
    pub fn par_for_each_chunk_with_commands(
        &mut self,
        world: &mut World,
        f: impl Fn(&mut Commands, RawChunk<'_>) + Send + Sync,
    ) {
        let alloc = world.commands().allocator();
        let buffers = self.par_run(world, |p, s, e, last, this| {
            let mut cmds = Commands::new(alloc.clone());
            unsafe { p.chunks(s, e, last, this, |c| f(&mut cmds, c)) };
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
