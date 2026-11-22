use std::sync::OnceLock;

use crate::{BlobId, ChannelId, ComponentId, EcsError, QueryData, QueryDesc, QueryState, Registry};

/// Name of the core singleton, which holds [`Time`] and [`FixedTime`].
pub const CORE: &str = "luna.core";

/// The built-in label of the `Fixed` stage. A `Fixed` system without `before` / `after` sits
/// at it: after the systems that run `before` it, before the systems that run `after` it.
pub const FIXED_ANCHOR: &str = "fixed.gameplay";

/// Stages run in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Runs once, on the first `run` after the system was added.
    Startup,
    First,
    PreUpdate,
    /// Runs 0..n times per run, one fixed step each, as [`FixedTime`] says; ordered around
    /// [`FIXED_ANCHOR`].
    Fixed,
    Update,
    PostUpdate,
    Render,
    Last,
}

impl Stage {
    pub const ALL: [Stage; 8] = [
        Stage::Startup,
        Stage::First,
        Stage::PreUpdate,
        Stage::Fixed,
        Stage::Update,
        Stage::PostUpdate,
        Stage::Render,
        Stage::Last,
    ];

    /// `snake_case` name, as agents and hot modules write it.
    pub fn name(self) -> &'static str {
        match self {
            Stage::Startup => "startup",
            Stage::First => "first",
            Stage::PreUpdate => "pre_update",
            Stage::Fixed => "fixed",
            Stage::Update => "update",
            Stage::PostUpdate => "post_update",
            Stage::Render => "render",
            Stage::Last => "last",
        }
    }
}

crate::component! {
    /// The frame clock, written by the runner on the `luna.core` singleton. Seconds.
    pub struct Time {
        #[unit(s)] pub delta: f64,
        #[unit(s)] pub elapsed: f64,
        pub frame: u64,
    }
}

impl Default for Time {
    fn default() -> Self {
        Time {
            delta: 0.0,
            elapsed: 0.0,
            frame: 0,
        }
    }
}

crate::component! {
    /// The fixed-step clock on the `luna.core` singleton. Each run adds `Time.delta` to
    /// `accumulator` and runs the `Fixed` stage `floor(accumulator / dt)` times, at most
    /// `max_steps_per_frame`; the steps beyond that are dropped and counted in `dropped`.
    /// Without a `Time` component the `Fixed` stage runs exactly once per run. `step` counts the
    /// steps run (during the `Fixed` stage: the one running), `alpha` is `accumulator / dt`
    /// after the `Fixed` stage ran, `resimulating` is set while a rollback re-runs steps (events
    /// sent meanwhile carry it) and `paused` stops steps and accumulation.
    pub struct FixedTime {
        #[unit(s)] pub dt: f64,
        pub step: u64,
        #[unit(s)] pub accumulator: f64,
        pub alpha: f64,
        pub max_steps_per_frame: u32,
        pub dropped: u64,
        pub resimulating: bool,
        pub paused: bool,
    }
}

impl Default for FixedTime {
    fn default() -> Self {
        FixedTime {
            dt: 1.0 / 60.0,
            step: 0,
            accumulator: 0.0,
            alpha: 0.0,
            max_steps_per_frame: 4,
            dropped: 0,
            resimulating: false,
            paused: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SystemId(u64);

/// What a system declares when it is registered: where it runs, its order constraints and the
/// data it touches. Declarations never reorder systems; debug builds check a running system's
/// accesses against them unless it is `exclusive`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemDesc {
    /// `<module>.<system>`.
    pub name: String,
    pub stage: Stage,
    /// Order points this system belongs to; other systems name them in `before` / `after`.
    pub labels: Vec<String>,
    /// Labels, or names of systems of the same rank, this system runs before.
    pub before: Vec<String>,
    pub after: Vec<String>,
    /// The query the schedule keeps for the system. Typed Rust systems take their terms from
    /// the query type.
    pub query: QueryDesc,
    /// Components (singleton ones included) read beyond the query.
    pub reads: Vec<ComponentId>,
    /// Reads every component, blob and event channel, including types registered later.
    pub reads_all: bool,
    /// Components written, inserted or removed beyond the query; writing implies reading.
    pub writes: Vec<ComponentId>,
    pub blob_reads: Vec<BlobId>,
    pub blob_writes: Vec<BlobId>,
    pub sends: Vec<ChannelId>,
    pub reads_events: Vec<ChannelId>,
    /// Runs the system's row ranges on the thread pool (serial below a row threshold).
    pub parallel: bool,
    /// Gets the whole Registry; its accesses are not checked.
    pub exclusive: bool,
}

impl SystemDesc {
    pub fn new(name: impl Into<String>, stage: Stage) -> Self {
        SystemDesc {
            name: name.into(),
            stage,
            labels: Vec::new(),
            before: Vec::new(),
            after: Vec::new(),
            query: QueryDesc::default(),
            reads: Vec::new(),
            reads_all: false,
            writes: Vec::new(),
            blob_reads: Vec::new(),
            blob_writes: Vec::new(),
            sends: Vec::new(),
            reads_events: Vec::new(),
            parallel: false,
            exclusive: false,
        }
    }
}

const READ: u8 = 1;
const WRITE: u8 = 2;

/// How a declaration names a component, blob or channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touched {
    /// Read.
    Read,
    /// Written through a query: other rows of it may be written meanwhile, so a chunk may not
    /// read it.
    QueryWrite,
    /// Written through the Registry, a command buffer or a system's own access.
    Write,
}

/// What a system declared it touches, listed once from its [`SystemDesc`]. It carries the
/// declaration, not a verdict: each checker reads a query write its own way.
#[derive(Default)]
pub struct DeclaredAccess {
    pub components: Vec<(ComponentId, Touched)>,
    pub blobs: Vec<(BlobId, Touched)>,
    pub channels: Vec<(ChannelId, Touched)>,
}

impl DeclaredAccess {
    /// The components, blobs and channels `desc` names, in the order the lists appear in it.
    pub fn of(desc: &SystemDesc) -> DeclaredAccess {
        let mut a = DeclaredAccess::default();
        for term in &desc.query.terms {
            match *term {
                crate::Access::Entity => {}
                crate::Access::Read(id) => a.components.push((id, Touched::Read)),
                crate::Access::Write(id) | crate::Access::WriteMarked(id) => {
                    a.components.push((id, Touched::QueryWrite))
                }
            }
        }
        a.components
            .extend(desc.reads.iter().map(|&id| (id, Touched::Read)));
        a.components
            .extend(desc.writes.iter().map(|&id| (id, Touched::Write)));
        a.blobs
            .extend(desc.blob_reads.iter().map(|&id| (id, Touched::Read)));
        a.blobs
            .extend(desc.blob_writes.iter().map(|&id| (id, Touched::Write)));
        a.channels
            .extend(desc.reads_events.iter().map(|&id| (id, Touched::Read)));
        a.channels
            .extend(desc.sends.iter().map(|&id| (id, Touched::Write)));
        a
    }
}

/// A running system's declared access, checked by the Registry in debug builds.
pub(crate) struct Guard {
    system: String,
    reads_all: bool,
    components: Vec<u8>,
    blobs: Vec<u8>,
    channels: Vec<u8>,
    violation: OnceLock<String>,
}

/// What the guard grants for a declaration: a query write is a read too, because the guard
/// checks what a system reaches for, not which rows it may look at.
fn bits(touched: Touched) -> u8 {
    match touched {
        Touched::Read => READ,
        Touched::QueryWrite | Touched::Write => READ | WRITE,
    }
}

fn grant(v: &mut Vec<u8>, id: u32, bits: u8) {
    let i = id as usize;
    if v.len() <= i {
        v.resize(i + 1, 0);
    }
    v[i] |= bits;
}

/// What a Registry access needs from the running system's declaration.
#[derive(Clone, Copy)]
pub(crate) enum Need {
    ReadComponent(ComponentId),
    WriteComponent(ComponentId),
    ReadBlob(BlobId),
    WriteBlob(BlobId),
    ReadEvents(ChannelId),
    Send(ChannelId),
}

impl Guard {
    fn new(desc: &SystemDesc) -> Guard {
        let mut g = Guard {
            system: desc.name.clone(),
            reads_all: desc.reads_all,
            components: Vec::new(),
            blobs: Vec::new(),
            channels: Vec::new(),
            violation: OnceLock::new(),
        };
        let declared = DeclaredAccess::of(desc);
        for (id, touched) in declared.components {
            grant(&mut g.components, id.0, bits(touched));
        }
        for (id, touched) in declared.blobs {
            grant(&mut g.blobs, id.0, bits(touched));
        }
        for (id, touched) in declared.channels {
            // Sending to a channel is not reading it: each needs its own declaration.
            let bit = match touched {
                Touched::Read => READ,
                Touched::QueryWrite | Touched::Write => WRITE,
            };
            grant(&mut g.channels, id.0, bit);
        }
        g
    }

    /// Records the first access the declaration does not cover.
    pub(crate) fn check(&self, registry: &Registry, need: Need) {
        let (table, id, bit) = match need {
            Need::ReadComponent(id) => (&self.components, id.0, READ),
            Need::WriteComponent(id) => (&self.components, id.0, WRITE),
            Need::ReadBlob(id) => (&self.blobs, id.0, READ),
            Need::WriteBlob(id) => (&self.blobs, id.0, WRITE),
            Need::ReadEvents(id) => (&self.channels, id.0, READ),
            Need::Send(id) => (&self.channels, id.0, WRITE),
        };
        if (bit == READ && self.reads_all)
            || table.get(id as usize).is_some_and(|g| g & bit != 0)
            || self.violation.get().is_some()
        {
            return;
        }
        let what = match need {
            Need::ReadComponent(id) | Need::WriteComponent(id) => format!(
                "component `{}`",
                registry.component_desc(id).map_or("?", |d| &d.name)
            ),
            Need::ReadBlob(id) | Need::WriteBlob(id) => {
                format!("blob `{}`", registry.blob_name(id).unwrap_or("?"))
            }
            Need::ReadEvents(id) | Need::Send(id) => format!(
                "channel `{}`",
                registry.channel_desc(id).map_or("?", |d| &d.record.name)
            ),
        };
        let verb = match need {
            Need::ReadComponent(_) | Need::ReadBlob(_) => "read",
            Need::WriteComponent(_) | Need::WriteBlob(_) => "wrote",
            Need::ReadEvents(_) => "read events of",
            Need::Send(_) => "sent to",
        };
        let _ = self.violation.set(format!(
            "system `{}` {verb} {what} without declaring it",
            self.system
        ));
    }
}

type SystemFn = Box<dyn FnMut(&mut Registry) + Send>;

struct System {
    id: SystemId,
    /// Ties in the order go to the lower rank, then to the earlier registration.
    rank: u32,
    desc: SystemDesc,
    run: SystemFn,
    /// `None` for exclusive systems.
    guard: Option<Box<Guard>>,
}

/// Runs systems one after another, each with exclusive access to the Registry, in stage order
/// and, within a stage, in the stable topological order of their `before` / `after`
/// constraints.
#[derive(Default)]
pub struct Schedule {
    /// In run order.
    systems: Vec<System>,
    next_id: u64,
    /// `(system, rank, why)` since the last `take_faults`.
    faults: Vec<(SystemId, u32, String)>,
}

impl Schedule {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an exclusive system without constraints or declared access; it ranks after every
    /// ranked system of its stage.
    pub fn add_system(
        &mut self,
        stage: Stage,
        name: impl Into<String>,
        run: impl FnMut(&mut Registry) + Send + 'static,
    ) -> SystemId {
        self.add_exclusive(u32::MAX, stage, name, run)
    }

    /// [`Schedule::add_system`] with a rank.
    pub fn add_exclusive(
        &mut self,
        rank: u32,
        stage: Stage,
        name: impl Into<String>,
        run: impl FnMut(&mut Registry) + Send + 'static,
    ) -> SystemId {
        let desc = SystemDesc {
            exclusive: true,
            ..SystemDesc::new(name, stage)
        };
        let id = self.next_id();
        self.insert(System {
            id,
            rank,
            desc,
            run: Box::new(run),
            guard: None,
        })
        .expect("a system without constraints cannot close a cycle");
        id
    }

    /// Adds a system that ranks after every ranked system of its stage. See
    /// [`Schedule::add_ranked`].
    pub fn add<Q: QueryData + 'static>(
        &mut self,
        registry: &mut Registry,
        desc: SystemDesc,
        run: impl FnMut(&mut Registry, &mut QueryState<Q>) + Send + 'static,
    ) -> Result<SystemId, EcsError> {
        self.add_ranked(u32::MAX, registry, desc, run)
    }

    /// Adds a system. The schedule keeps its query (terms from `Q` when it has any, else from
    /// `desc.query`) and hands it to every run. Fails with `OrderCycle` if the constraints
    /// close a cycle, and adds nothing then. `rank` breaks ties in the order (the App passes the
    /// module's load order); `before` / `after` naming a system match only systems of the same
    /// rank, naming a label match any.
    pub fn add_ranked<Q: QueryData + 'static>(
        &mut self,
        rank: u32,
        registry: &mut Registry,
        mut desc: SystemDesc,
        mut run: impl FnMut(&mut Registry, &mut QueryState<Q>) + Send + 'static,
    ) -> Result<SystemId, EcsError> {
        let mut terms = Vec::new();
        Q::terms(registry, &mut terms);
        if !terms.is_empty() {
            desc.query.terms = terms;
        }
        let mut query = registry.query_dynamic(desc.query.clone())?.typed::<Q>();
        query.parallel = desc.parallel;
        let id = self.next_id();
        self.insert(System {
            id,
            rank,
            guard: (!desc.exclusive).then(|| Box::new(Guard::new(&desc))),
            desc,
            run: Box::new(move |w| run(w, &mut query)),
        })?;
        Ok(id)
    }

    fn next_id(&mut self) -> SystemId {
        self.next_id += 1;
        SystemId(self.next_id)
    }

    fn insert(&mut self, s: System) -> Result<(), EcsError> {
        self.systems.push(s);
        self.resolve().inspect_err(|_| {
            self.systems.pop();
        })
    }

    pub fn remove_system(&mut self, id: SystemId) -> bool {
        let before = self.systems.len();
        self.systems.retain(|s| s.id != id);
        // Removing systems cannot close a cycle; the order stays a function of the systems.
        let _ = self.resolve();
        self.systems.len() != before
    }

    pub fn system_names(&self) -> impl Iterator<Item = (Stage, &str)> {
        self.systems
            .iter()
            .map(|s| (s.desc.stage, s.desc.name.as_str()))
    }

    /// Every system with its declaration, in run order.
    pub fn systems(&self) -> impl Iterator<Item = (SystemId, &SystemDesc)> {
        self.systems.iter().map(|s| (s.id, &s.desc))
    }

    /// Systems that panicked or whose accesses broke their declaration (debug builds) since the
    /// last call, with the panic message or the first violation of each run.
    pub fn take_faults(&mut self) -> Vec<(SystemId, String)> {
        let faults = std::mem::take(&mut self.faults);
        faults.into_iter().map(|(id, _, why)| (id, why)).collect()
    }

    /// Sorts the systems by stage, then each stage topologically; leaves them untouched on a
    /// cycle.
    fn resolve(&mut self) -> Result<(), EcsError> {
        let mut order = Vec::with_capacity(self.systems.len());
        for stage in Stage::ALL {
            let members: Vec<usize> = (0..self.systems.len())
                .filter(|&i| self.systems[i].desc.stage == stage)
                .collect();
            order.extend(sort_stage(&self.systems, &members, stage == Stage::Fixed)?);
        }
        let mut slots: Vec<Option<System>> = self.systems.drain(..).map(Some).collect();
        self.systems = order
            .into_iter()
            .map(|i| slots[i].take().unwrap())
            .collect();
        Ok(())
    }

    /// Runs every system once; each system run takes one tick for all its writes. The `Fixed`
    /// stage runs as many times as [`FixedTime`] says.
    pub fn run(&mut self, registry: &mut Registry) {
        let startup: Vec<System> = self
            .systems
            .extract_if(.., |s| s.desc.stage == Stage::Startup)
            .collect();
        for mut s in startup {
            run_system(&mut s, registry, &mut self.faults);
        }
        let (fixed, after) = self.fixed_range();
        for s in &mut self.systems[..fixed] {
            run_system(s, registry, &mut self.faults);
        }
        if fixed < after {
            let n = begin_fixed(registry);
            self.fixed_steps(registry, n);
            end_fixed(registry);
        }
        for s in &mut self.systems[after..] {
            run_system(s, registry, &mut self.faults);
        }
        registry.end_run();
    }

    /// Runs the `Fixed` stage `n` times now, one fixed step each, whatever [`FixedTime`] says
    /// about accumulated time or pausing; no other stage runs.
    pub fn run_fixed(&mut self, registry: &mut Registry, n: u64) {
        self.fixed_steps(registry, n);
        registry.end_run();
    }

    /// Where the `Fixed` stage's systems start and end in run order.
    fn fixed_range(&self) -> (usize, usize) {
        let at = |stage| self.systems.partition_point(|s| s.desc.stage < stage);
        (at(Stage::Fixed), at(Stage::Update))
    }

    fn fixed_steps(&mut self, registry: &mut Registry, n: u64) {
        let (fixed, after) = self.fixed_range();
        for _ in 0..n {
            begin_step(registry);
            for s in &mut self.systems[fixed..after] {
                run_system(s, registry, &mut self.faults);
            }
        }
    }
}

/// Runs `s` unless a system of the same rank (its module) faulted earlier in this run. A panic
/// is caught and recorded as a fault, so the rest of the schedule still runs.
fn run_system(s: &mut System, registry: &mut Registry, faults: &mut Vec<(SystemId, u32, String)>) {
    if s.rank != u32::MAX && faults.iter().any(|f| f.1 == s.rank) {
        return;
    }
    registry.begin_run();
    if cfg!(debug_assertions) {
        registry.guard = s.guard.take();
    }
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (s.run)(registry)));
    let mut violation = None;
    if let Some(mut g) = registry.guard.take() {
        violation = g.violation.take();
        s.guard = Some(g);
    }
    if let Err(p) = ran {
        let text = p.downcast_ref::<&str>().map(|t| t.to_string());
        let text = text.or_else(|| p.downcast_ref::<String>().cloned());
        violation = Some(format!(
            "system `{}` panicked: {}",
            s.desc.name,
            text.as_deref().unwrap_or("a panic without a message")
        ));
    }
    if let Some(why) = violation {
        faults.push((s.id, s.rank, why));
    }
}

fn fixed_time(registry: &mut Registry) -> &mut FixedTime {
    let core = registry.singleton(CORE);
    if registry.get::<FixedTime>(core).is_none() {
        registry.insert(core, (FixedTime::default(),));
    }
    registry.get_mut::<FixedTime>(core).unwrap()
}

/// Accumulates the frame's time and returns the number of fixed steps to run.
fn begin_fixed(registry: &mut Registry) -> u64 {
    registry.begin_run();
    let core = registry.singleton(CORE);
    let delta = registry.get::<Time>(core).map(|t| t.delta);
    let ft = fixed_time(registry);
    if ft.paused || ft.dt.is_nan() || ft.dt <= 0.0 {
        return 0;
    }
    let Some(delta) = delta else {
        return 1;
    };
    ft.accumulator += delta.max(0.0);
    let due = (ft.accumulator / ft.dt).floor();
    ft.accumulator = (ft.accumulator - due * ft.dt).max(0.0);
    let due = due as u64;
    let run = due.min(u64::from(ft.max_steps_per_frame));
    ft.dropped += due - run;
    run
}

fn begin_step(registry: &mut Registry) {
    registry.begin_run();
    let ft = fixed_time(registry);
    ft.step += 1;
    let (step, resimulating) = (ft.step, ft.resimulating);
    registry.set_event_header(step, resimulating);
}

fn end_fixed(registry: &mut Registry) {
    registry.begin_run();
    let ft = fixed_time(registry);
    if ft.dt > 0.0 {
        ft.alpha = ft.accumulator / ft.dt;
    }
}

/// The stage's members (indices into `all`) in stable topological order of their constraints,
/// ties broken by (rank, registration). With `anchored`, a node labelled [`FIXED_ANCHOR`] joins
/// the sort without being returned, and members without constraints carry that label too.
fn sort_stage(all: &[System], members: &[usize], anchored: bool) -> Result<Vec<usize>, EcsError> {
    let m = members.len();
    let n = m + usize::from(anchored);
    let sys = |k: usize| (k < m).then(|| &all[members[k]]);
    let at_anchor =
        |k: usize| sys(k).is_none_or(|t| t.desc.before.is_empty() && t.desc.after.is_empty());
    let targets = |s: &System, x: &str| -> Vec<usize> {
        (0..n)
            .filter(|&k| {
                let labelled = anchored && x == FIXED_ANCHOR && at_anchor(k);
                labelled
                    || sys(k).is_some_and(|t| {
                        t.desc.labels.iter().any(|l| l == x)
                            || (t.desc.name == x && t.rank == s.rank)
                    })
            })
            .collect()
    };
    let (mut succ, mut pred) = (vec![Vec::new(); n], vec![Vec::new(); n]);
    let mut edge = |a: usize, b: usize| {
        if a != b {
            succ[a].push(b);
            pred[b].push(a);
        }
    };
    for (a, &i) in members.iter().enumerate() {
        let s = &all[i];
        for x in &s.desc.before {
            targets(s, x).into_iter().for_each(|b| edge(a, b));
        }
        for x in &s.desc.after {
            targets(s, x).into_iter().for_each(|b| edge(b, a));
        }
    }
    let key = |k: usize| sys(k).map_or((0, SystemId(0)), |t| (t.rank, t.id));
    let name = |k: usize| sys(k).map_or(FIXED_ANCHOR.to_string(), |t| t.desc.name.clone());
    let mut waiting: Vec<usize> = pred.iter().map(Vec::len).collect();
    let mut done = vec![false; n];
    let mut out = Vec::with_capacity(m);
    for _ in 0..n {
        let Some(k) = (0..n)
            .filter(|&k| !done[k] && waiting[k] == 0)
            .min_by_key(|&k| key(k))
        else {
            let start = (0..n).find(|&k| !done[k]).unwrap();
            let cycle = find_cycle(start, &pred, &done, key);
            return Err(EcsError::OrderCycle(cycle.into_iter().map(name).collect()));
        };
        done[k] = true;
        if k < m {
            out.push(members[k]);
        }
        for &b in &succ[k] {
            waiting[b] -= 1;
        }
    }
    Ok(out)
}

/// Walks back from `start` through systems not yet ordered (each has one waiting
/// predecessor) until one repeats; returns that cycle in run order, from its lowest key.
fn find_cycle<K: Ord>(
    start: usize,
    pred: &[Vec<usize>],
    done: &[bool],
    key: impl Fn(usize) -> K,
) -> Vec<usize> {
    let mut path = vec![start];
    loop {
        let last = *path.last().unwrap();
        let p = *pred[last].iter().find(|&&p| !done[p]).unwrap();
        if let Some(at) = path.iter().position(|&x| x == p) {
            let mut cycle: Vec<usize> = path[at..].iter().rev().copied().collect();
            let first = (0..cycle.len()).min_by_key(|&i| key(cycle[i])).unwrap();
            cycle.rotate_left(first);
            return cycle;
        }
        path.push(p);
    }
}
