use luna_ecs::{
    BlobId, ChangeFeed, ChangeLogKey, ChannelId, Component, Entity, EventCursor, Hierarchy, Poll,
    QueryState, Registry, ScalarKind, Symbol, component,
};

use crate::TimerFired;

/// No symbol: a machine without a state, no requested state, or (in `Transition::from`) any
/// state.
pub const NONE: u32 = u32::MAX;

/// `Transition::on`: the machine's entity got a `TimerFired` since the last evaluation.
pub const ON_TIMER: u32 = 0;
/// `Transition::on`: an event arrived on the channel named by `Transition::channel` since the
/// last evaluation, and the record's first entity field is the machine's entity (or the record
/// has no entity field, or it is empty).
pub const ON_EVENT: u32 = 1;
/// `Transition::on`: the machine's entity holds a tag in the subtree of `Transition::tag`.
pub const ON_TAG: u32 = 2;
/// `Transition::on`: the machine's entity holds no tag in the subtree of `Transition::tag`.
pub const ON_NO_TAG: u32 = 3;
/// `Transition::on`: the field `Transition::field` of the component `Transition::component` on
/// the machine's entity compares to `Transition::value` by `Transition::op`. False without the
/// component, or without a numeric scalar field of that name.
pub const ON_FIELD: u32 = 4;

/// `Transition::op`: the field equals the value.
pub const CMP_EQ: u32 = 0;
/// `Transition::op`: the field differs from the value.
pub const CMP_NE: u32 = 1;
/// `Transition::op`: the field is below the value.
pub const CMP_LT: u32 = 2;
/// `Transition::op`: the field is at most the value.
pub const CMP_LE: u32 = 3;
/// `Transition::op`: the field is above the value.
pub const CMP_GT: u32 = 4;
/// `Transition::op`: the field is at least the value.
pub const CMP_GE: u32 = 5;

/// The blob on the `luna.logic` singleton holding where `luna.logic.states` reads each channel.
/// See [`APP_STATE_CURSORS_BLOB`] for the layout.
pub const STATE_CURSORS_BLOB: &str = "luna-logic::state_cursors";
/// The blob on the `luna.logic` singleton holding where `luna.logic.app_state` reads each
/// channel: pairs of little-endian `u64`s, the symbol of the channel's record name and the
/// sequence number of the next event to read. Being Registry data, a restored snapshot rewinds it.
pub const APP_STATE_CURSORS_BLOB: &str = "luna-logic::app_state_cursors";

component! {
    /// A state machine instance. `def` names the entity holding its [`StateMachineDef`];
    /// `state` and `previous` are state symbols, `entered_step` the fixed step it entered
    /// `state`. Writing a state symbol to `next` requests that state: it is entered at the next
    /// evaluation, before any transition. A machine without a state enters its definition's
    /// initial state.
    pub struct StateMachine {
        pub def: Option<Entity>,
        pub entered_step: u64,
        pub state: u32,
        pub previous: u32,
        pub next: u32,
    }
    flags: ROLLBACK
}

component! {
    /// A state machine definition: the initial state symbol. Its transitions are the
    /// [`Transition`] components of its children, in sibling order.
    pub struct StateMachineDef {
        pub initial: u32,
    }
}

component! {
    /// One transition of a definition, on a child of the definition entity: from `from` (or any
    /// state for [`NONE`]) to `to` when the condition `on` holds: `ON_TIMER`, `ON_EVENT` with
    /// `channel` the symbol of the channel's record name, `ON_TAG` and `ON_NO_TAG` with `tag` a
    /// tag symbol, `ON_FIELD` with `component` and `field` the symbols of a component's and a
    /// field's name, `op` a `CMP_*` and `value` the constant. Among the transitions that hold,
    /// the highest `priority` wins, then the first in sibling order.
    pub struct Transition {
        pub from: u32,
        pub to: u32,
        pub on: u32,
        pub channel: u32,
        pub priority: i32,
        pub tag: u32,
        pub component: u32,
        pub field: u32,
        pub op: u32,
        pub value: f64,
    }
}

component! {
    /// Sent to the `luna-logic::StateChanged` channel when `entity`'s machine leaves `from`
    /// ([`NONE`] when it had no state) for `to`.
    pub struct StateChanged {
        pub entity: Entity,
        pub from: u32,
        pub to: u32,
    }
}

component! {
    /// Despawned (with its subtree) when the app state `state` is left.
    pub struct StateScoped {
        pub state: u32,
    }
}

impl Default for StateMachine {
    fn default() -> Self {
        StateMachine {
            def: None,
            entered_step: 0,
            state: NONE,
            previous: NONE,
            next: NONE,
        }
    }
}

impl Default for Transition {
    fn default() -> Self {
        Transition {
            from: NONE,
            to: NONE,
            on: ON_TIMER,
            channel: NONE,
            priority: 0,
            tag: NONE,
            component: NONE,
            field: NONE,
            op: CMP_EQ,
            value: 0.0,
        }
    }
}

impl StateMachine {
    pub fn new(def: Entity) -> Self {
        StateMachine {
            def: Some(def),
            ..Default::default()
        }
    }

    /// Enters `to` at fixed step `step` and returns the state it left.
    pub fn enter(&mut self, to: u32, step: u64) -> u32 {
        let from = self.state;
        self.previous = from;
        self.state = to;
        self.next = NONE;
        self.entered_step = step;
        from
    }
}

impl Transition {
    /// From state `from` to `to` when the machine's timer fires.
    pub fn on_timer(registry: &mut Registry, from: &str, to: &str) -> Self {
        Transition {
            from: registry.intern(from).0,
            to: registry.intern(to).0,
            ..Default::default()
        }
    }

    /// From state `from` to `to` when an event aimed at the machine arrives on `channel`.
    pub fn on_event(registry: &mut Registry, from: &str, to: &str, channel: &str) -> Self {
        Transition {
            on: ON_EVENT,
            channel: registry.intern(channel).0,
            ..Transition::on_timer(registry, from, to)
        }
    }

    /// From state `from` to `to` while the machine's entity holds a tag in `tag`'s subtree
    /// (`present`), or holds none (`!present`).
    pub fn on_tag(registry: &mut Registry, from: &str, to: &str, tag: &str, present: bool) -> Self {
        Transition {
            on: if present { ON_TAG } else { ON_NO_TAG },
            tag: registry.intern(tag).0,
            ..Transition::on_timer(registry, from, to)
        }
    }

    /// From state `from` to `to` while `field` of the machine entity's `component` (a
    /// registered name) compares to `value` by `op` (a `CMP_*`).
    pub fn on_field(
        registry: &mut Registry,
        from: &str,
        to: &str,
        component: &str,
        field: &str,
        op: u32,
        value: f64,
    ) -> Self {
        Transition {
            on: ON_FIELD,
            component: registry.intern(component).0,
            field: registry.intern(field).0,
            op,
            value,
            ..Transition::on_timer(registry, from, to)
        }
    }
}

impl StateMachineDef {
    /// Spawns a definition entity with one child per transition.
    pub fn spawn(registry: &mut Registry, initial: &str, transitions: &[Transition]) -> Entity {
        let initial = registry.intern(initial).0;
        let def = registry.spawn((StateMachineDef { initial },));
        for &t in transitions {
            let child = registry.spawn((t,));
            registry
                .attach(child, def, None)
                .expect("both entities are alive");
        }
        def
    }
}

impl StateChanged {
    pub fn from_bytes(b: &[u8]) -> StateChanged {
        crate::read_record(b)
    }
}

/// The `StateChanged` channel. Panics if `luna.logic` never loaded in this Registry.
pub fn state_channel(registry: &Registry) -> ChannelId {
    registry
        .channel_id(StateChanged::NAME)
        .expect("luna.logic registers the StateChanged channel at load")
}

/// Requests the app state `name`: `luna.logic.app_state` enters it at the start of the next
/// `PreUpdate`.
pub fn set_app_state(registry: &mut Registry, name: &str) {
    let next = registry.intern(name).0;
    let e = registry.singleton(crate::LOGIC);
    match registry.get_mut::<StateMachine>(e) {
        Some(m) => m.next = next,
        None => {
            registry.insert(
                e,
                (StateMachine {
                    next,
                    ..Default::default()
                },),
            );
        }
    }
}

/// The current app state, if one was entered.
pub fn app_state(registry: &Registry) -> Option<Symbol> {
    let m = registry.get::<StateMachine>(registry.find_singleton(crate::LOGIC)?)?;
    (m.state != NONE).then_some(Symbol(m.state))
}

struct Def {
    entity: Entity,
    initial: u32,
    transitions: Vec<Transition>,
    /// Some condition reads the machine's entity (tags, fields).
    reads_entity: bool,
}

/// The cached definition of machine `m`.
fn find<'a>(defs: &'a [Def], m: &StateMachine) -> Option<&'a Def> {
    let at = defs.binary_search_by_key(&m.def?, |d| d.entity).ok()?;
    Some(&defs[at])
}

/// What transitions can see in one evaluation.
pub(crate) struct Seen<'a> {
    /// Sorted by entity.
    defs: &'a [Def],
    /// Entities whose timer fired, sorted.
    fired: Vec<Entity>,
    /// (channel symbol, target or `None` for everyone), sorted.
    events: Vec<(u32, Option<Entity>)>,
    /// (machine entity, index of a tag or field transition of its definition that holds),
    /// sorted.
    held: Vec<(Entity, usize)>,
}

impl Seen<'_> {
    /// Whether machine `m` may take a tag or field transition now, which [`Seen::probe`] must
    /// evaluate before [`Seen::choose`].
    pub(crate) fn wants_probe(&self, m: &StateMachine) -> bool {
        m.next == NONE && m.state != NONE && find(self.defs, m).is_some_and(|d| d.reads_entity)
    }

    /// Whether any definition has a tag or field condition.
    pub(crate) fn reads_entities(&self) -> bool {
        self.defs.iter().any(|d| d.reads_entity)
    }

    /// Evaluates the tag and field conditions of `machines` (those [`Seen::wants_probe`]) that
    /// leave their current state.
    pub(crate) fn probe(&mut self, registry: &Registry, machines: &[(Entity, StateMachine)]) {
        for (entity, m) in machines {
            if !self.wants_probe(m) {
                continue;
            }
            let def = find(self.defs, m).expect("wants_probe found it");
            for (i, t) in def.transitions.iter().enumerate() {
                let holds = (t.from == NONE || t.from == m.state)
                    && match t.on {
                        ON_TAG => tagged(registry, *entity, t.tag),
                        ON_NO_TAG => !tagged(registry, *entity, t.tag),
                        ON_FIELD => compare(registry, *entity, t),
                        _ => false,
                    };
                if holds {
                    self.held.push((*entity, i));
                }
            }
        }
        self.held.sort_unstable();
    }

    /// The state machine `m` of `entity` moves to: the requested `next`, else its initial state
    /// if it has none, else the target of the winning transition.
    pub(crate) fn choose(&self, entity: Entity, m: &StateMachine) -> Option<u32> {
        if m.next != NONE {
            return Some(m.next);
        }
        let def = find(self.defs, m)?;
        if m.state == NONE {
            return Some(def.initial);
        }
        let mut best: Option<&Transition> = None;
        for (i, t) in def.transitions.iter().enumerate() {
            let holds = match t.on {
                ON_TIMER => self.fired.binary_search(&entity).is_ok(),
                ON_EVENT => [Some(entity), None]
                    .iter()
                    .any(|&to| self.events.binary_search(&(t.channel, to)).is_ok()),
                _ => self.held.binary_search(&(entity, i)).is_ok(),
            };
            if (t.from == NONE || t.from == m.state)
                && holds
                && best.is_none_or(|b| t.priority > b.priority)
            {
                best = Some(t);
            }
        }
        best.map(|t| t.to)
    }
}

/// Whether `e` holds a tag in `root`'s subtree, spilled tags included.
fn tagged(registry: &Registry, e: Entity, root: u32) -> bool {
    crate::tags_of(registry, e).any(|t| {
        std::iter::successors(Some(t), |&s| registry.symbol_parent(s)).any(|s| s.0 == root)
    })
}

/// Whether the field compare of `t` holds on `e`.
fn compare(registry: &Registry, e: Entity, t: &Transition) -> bool {
    let name = |s: u32| registry.symbol_name(Symbol(s));
    let Some(id) = name(t.component).and_then(|n| registry.component_id_by_name(n)) else {
        return false;
    };
    let desc = registry.component_desc(id).expect("registered");
    let field = name(t.field).and_then(|n| desc.fields.iter().find(|f| f.name == n));
    let (Some(f), Some(p)) = (field.filter(|f| f.count == 1), registry.get_raw(e, id)) else {
        return false;
    };
    // SAFETY: a registered descriptor's fields lie inside the component's bytes.
    let b = unsafe { std::slice::from_raw_parts(p.add(f.offset as usize), f.kind.size() as usize) };
    let Some(v) = number(f.kind, b) else {
        return false;
    };
    match t.op {
        CMP_EQ => v == t.value,
        CMP_NE => v != t.value,
        CMP_LT => v < t.value,
        CMP_LE => v <= t.value,
        CMP_GT => v > t.value,
        CMP_GE => v >= t.value,
        _ => false,
    }
}

/// A numeric scalar's value (64-bit integers rounded to the nearest `f64`); `None` for entities.
fn number(kind: ScalarKind, b: &[u8]) -> Option<f64> {
    use ScalarKind as K;
    let n = |b: &[u8]| -> [u8; 8] {
        let mut a = [0; 8];
        a[..b.len()].copy_from_slice(b);
        a
    };
    let [b0, b1, b2, b3, ..] = n(b);
    Some(match kind {
        K::U8 => b0 as f64,
        K::I8 => b0 as i8 as f64,
        K::Bool => (b0 != 0) as u8 as f64,
        K::U16 => u16::from_ne_bytes([b0, b1]) as f64,
        K::I16 => i16::from_ne_bytes([b0, b1]) as f64,
        K::U32 => u32::from_ne_bytes([b0, b1, b2, b3]) as f64,
        K::I32 => i32::from_ne_bytes([b0, b1, b2, b3]) as f64,
        K::F32 => f32::from_ne_bytes([b0, b1, b2, b3]) as f64,
        K::U64 => u64::from_ne_bytes(n(b)) as f64,
        K::I64 => i64::from_ne_bytes(n(b)) as f64,
        K::F64 => f64::from_ne_bytes(n(b)),
        K::Entity => return None,
    })
}

/// An evaluating system's cache of the definitions, synced from the change logs, and its
/// cursors into the channels they read, whose positions live in a blob on the `luna.logic`
/// singleton.
pub(crate) struct Watch {
    blob: BlobId,
    all_defs: QueryState<(Entity, &'static StateMachineDef)>,
    /// The change logs of `StateMachineDef`, `Transition` and `Hierarchy`, and where they were
    /// read to.
    feed: ChangeFeed,
    /// Sorted by entity; made from a full pass on the feed's first poll.
    defs: Vec<Def>,
    /// (channel symbol, cursor, byte offset of the record's first entity field); the first is
    /// `TimerFired`.
    channels: Vec<(u32, EventCursor, Option<usize>)>,
    /// Symbols of channels named by `ON_EVENT` transitions but not registered yet.
    pending: Vec<u32>,
}

impl Watch {
    pub(crate) fn new(registry: &mut Registry, blob: &str) -> Watch {
        registry.register::<StateMachineDef>();
        registry.register::<Transition>();
        registry.register::<Hierarchy>();
        let timers = registry.channel_cursor(crate::timer_channel(registry));
        Watch {
            blob: registry.register_blob(blob),
            all_defs: registry.query(),
            feed: ChangeFeed::default(),
            defs: Vec::new(),
            channels: vec![(registry.intern(TimerFired::NAME).0, timers, None)],
            pending: Vec::new(),
        }
    }

    /// Syncs the definitions and reads the events since the last call.
    pub(crate) fn gather(&mut self, registry: &mut Registry) -> Seen<'_> {
        self.sync(registry);
        for s in std::mem::take(&mut self.pending) {
            self.watch(registry, s);
        }
        let logic = registry.find_singleton(crate::LOGIC);
        if let Some(saved) = logic.and_then(|e| registry.blob(e, self.blob)) {
            for &[symbol, next] in saved.as_chunks::<8>().0.as_chunks::<2>().0 {
                let symbol = u32::try_from(u64::from_le_bytes(symbol)).unwrap_or(NONE);
                if let Some(c) = self.channels.iter_mut().find(|c| c.0 == symbol) {
                    c.1.next = u64::from_le_bytes(next);
                }
            }
        }

        let (timers, channels) = self.channels.split_first_mut().expect("TimerFired");
        let mut fired: Vec<Entity> = read(registry, &mut timers.1)
            .map(|ev| TimerFired::from_bytes(ev.record).entity)
            .collect();
        fired.sort();
        fired.dedup();

        let mut events = Vec::new();
        for (channel, cursor, at) in channels {
            events.extend(read(registry, cursor).map(|ev| {
                let target = at.and_then(|at| {
                    let bits = ev.record[at..at + 8]
                        .try_into()
                        .expect("8-byte entity field");
                    Entity::from_bits(u64::from_ne_bytes(bits))
                });
                (*channel, target)
            }));
        }
        events.sort();
        events.dedup();

        if let Some(logic) = logic {
            let positions: Vec<u8> = (self.channels.iter())
                .flat_map(|(s, c, _)| [*s as u64, c.next])
                .flat_map(u64::to_le_bytes)
                .collect();
            if registry.blob(logic, self.blob) != Some(&positions[..]) {
                registry.set_blob(logic, self.blob, positions);
            }
        }
        Seen {
            defs: &self.defs,
            fired,
            events,
            held: Vec::new(),
        }
    }

    /// Brings the cached definitions up to date: the logged entities and their parents are
    /// looked at again; after a missed log, every definition.
    fn sync(&mut self, registry: &mut Registry) {
        let mut dirty = match self.feed.poll(registry, |w| {
            [
                w.register::<StateMachineDef>(),
                w.register::<Transition>(),
                w.register::<Hierarchy>(),
            ]
            .map(ChangeLogKey::Component)
            .to_vec()
        }) {
            Poll::Changed(dirty) => {
                let parents: Vec<Entity> =
                    dirty.iter().filter_map(|&e| registry.parent(e)).collect();
                dirty.into_iter().chain(parents).collect()
            }
            Poll::Nothing => return,
            Poll::Missed => {
                self.defs.clear();
                let mut all = Vec::new();
                self.all_defs.for_each(registry, |(e, _)| all.push(e));
                all
            }
        };
        dirty.sort();
        dirty.dedup();
        for e in dirty {
            self.refresh(registry, e);
        }
    }

    /// Caches the definition on `e` again, or drops it if `e` holds none.
    fn refresh(&mut self, registry: &Registry, e: Entity) {
        let at = self.defs.binary_search_by_key(&e, |d| d.entity);
        let Some(d) = registry.get::<StateMachineDef>(e) else {
            if let Ok(i) = at {
                self.defs.remove(i);
            }
            return;
        };
        let transitions: Vec<Transition> = (registry.children(e))
            .filter_map(|c| registry.get::<Transition>(c).copied())
            .collect();
        for t in &transitions {
            if t.on == ON_EVENT && !self.channels.iter().any(|c| c.0 == t.channel) {
                self.watch(registry, t.channel);
            }
        }
        let def = Def {
            entity: e,
            initial: d.initial,
            reads_entity: (transitions.iter())
                .any(|t| matches!(t.on, ON_TAG | ON_NO_TAG | ON_FIELD)),
            transitions,
        };
        match at {
            Ok(i) => self.defs[i] = def,
            Err(i) => self.defs.insert(i, def),
        }
    }

    /// Starts reading the channel named by `symbol` from its end, or remembers it until it is
    /// registered.
    fn watch(&mut self, registry: &Registry, symbol: u32) {
        let Some(id) = registry
            .symbol_name(Symbol(symbol))
            .and_then(|n| registry.channel_id(n))
        else {
            if !self.pending.contains(&symbol) {
                self.pending.push(symbol);
            }
            return;
        };
        let record = &registry.channel_desc(id).expect("registered").record;
        let at = record
            .fields
            .iter()
            .find(|f| f.kind == ScalarKind::Entity)
            .map(|f| f.offset as usize);
        self.channels
            .push((symbol, registry.channel_cursor(id), at));
    }
}

/// The events after the cursor; a reader that fell behind starts at the oldest event kept.
fn read<'a>(
    registry: &'a Registry,
    cursor: &mut EventCursor,
) -> impl Iterator<Item = luna_ecs::Event<'a>> + use<'a> {
    match registry.read_events(cursor) {
        Ok(evs) => evs,
        Err(_) => registry
            .read_events(cursor)
            .expect("the cursor moved to a kept event"),
    }
}
