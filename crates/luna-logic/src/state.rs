use luna_ecs::{
    ChannelId, Component, Entity, EventCursor, QueryState, ScalarKind, Symbol, World, component,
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
    /// state for [`NONE`]) to `to` when the condition `on` holds (`ON_TIMER`, `ON_EVENT` with
    /// `channel` the symbol of the channel's record name). Among the transitions that hold, the
    /// highest `priority` wins, then the first in sibling order.
    pub struct Transition {
        pub from: u32,
        pub to: u32,
        pub on: u32,
        pub channel: u32,
        pub priority: i32,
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
    pub fn on_timer(world: &mut World, from: &str, to: &str) -> Self {
        Transition {
            from: world.intern(from).0,
            to: world.intern(to).0,
            ..Default::default()
        }
    }

    /// From state `from` to `to` when an event aimed at the machine arrives on `channel`.
    pub fn on_event(world: &mut World, from: &str, to: &str, channel: &str) -> Self {
        Transition {
            on: ON_EVENT,
            channel: world.intern(channel).0,
            ..Transition::on_timer(world, from, to)
        }
    }
}

impl StateMachineDef {
    /// Spawns a definition entity with one child per transition.
    pub fn spawn(world: &mut World, initial: &str, transitions: &[Transition]) -> Entity {
        let initial = world.intern(initial).0;
        let def = world.spawn((StateMachineDef { initial },));
        for &t in transitions {
            let child = world.spawn((t,));
            world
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

/// The `StateChanged` channel. Panics if `luna.logic` never loaded in this World.
pub fn state_channel(world: &World) -> ChannelId {
    world
        .channel_id(StateChanged::NAME)
        .expect("luna.logic registers the StateChanged channel at load")
}

/// Requests the app state `name`: `luna.logic.app_state` enters it at the start of the next
/// `PreUpdate`.
pub fn set_app_state(world: &mut World, name: &str) {
    let next = world.intern(name).0;
    let e = world.singleton(crate::LOGIC);
    match world.get_mut::<StateMachine>(e) {
        Some(m) => m.next = next,
        None => {
            world.insert(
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
pub fn app_state(world: &World) -> Option<Symbol> {
    let m = world.get::<StateMachine>(world.find_singleton(crate::LOGIC)?)?;
    (m.state != NONE).then_some(Symbol(m.state))
}

struct Def {
    entity: Entity,
    initial: u32,
    transitions: Vec<Transition>,
}

/// What transitions can see in one evaluation.
pub(crate) struct Seen {
    /// Sorted by entity.
    defs: Vec<Def>,
    /// Entities whose timer fired, sorted.
    fired: Vec<Entity>,
    /// (channel symbol, target or `None` for everyone), sorted.
    events: Vec<(u32, Option<Entity>)>,
}

impl Seen {
    /// The state machine `m` of `entity` moves to: the requested `next`, else its initial state
    /// if it has none, else the target of the winning transition.
    pub(crate) fn choose(&self, entity: Entity, m: &StateMachine) -> Option<u32> {
        if m.next != NONE {
            return Some(m.next);
        }
        let def = m.def?;
        let def = &self.defs[self.defs.binary_search_by_key(&def, |d| d.entity).ok()?];
        if m.state == NONE {
            return Some(def.initial);
        }
        let mut best: Option<&Transition> = None;
        for t in &def.transitions {
            let holds = match t.on {
                ON_TIMER => self.fired.binary_search(&entity).is_ok(),
                ON_EVENT => [Some(entity), None]
                    .iter()
                    .any(|&to| self.events.binary_search(&(t.channel, to)).is_ok()),
                _ => false,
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

/// An evaluating system's view of the definitions and its cursors into the channels they read.
pub(crate) struct Watch {
    defs: QueryState<(Entity, &'static StateMachineDef)>,
    timers: EventCursor,
    /// (channel symbol, cursor, byte offset of the record's first entity field).
    channels: Vec<(u32, EventCursor, Option<usize>)>,
}

impl Watch {
    pub(crate) fn new(world: &mut World) -> Watch {
        Watch {
            defs: world.query(),
            timers: world.channel_cursor(crate::timer_channel(world)),
            channels: Vec::new(),
        }
    }

    /// Reads the definitions and the events since the last call.
    // shortcut: re-reads every definition each evaluation; cache them from the change logs
    // once games hold many definitions.
    pub(crate) fn gather(&mut self, world: &mut World) -> Seen {
        let mut defs = Vec::new();
        self.defs.for_each(world, |(entity, d)| {
            defs.push(Def {
                entity,
                initial: d.initial,
                transitions: Vec::new(),
            })
        });
        defs.sort_by_key(|d| d.entity);
        for d in &mut defs {
            let ts = world
                .children(d.entity)
                .filter_map(|c| world.get::<Transition>(c));
            d.transitions.extend(ts);
            for t in &d.transitions {
                if t.on == ON_EVENT && !self.channels.iter().any(|c| c.0 == t.channel) {
                    self.watch(world, t.channel);
                }
            }
        }

        let mut fired: Vec<Entity> = read(world, &mut self.timers)
            .map(|ev| TimerFired::from_bytes(ev.record).entity)
            .collect();
        fired.sort();
        fired.dedup();

        let mut events = Vec::new();
        for (channel, cursor, at) in &mut self.channels {
            events.extend(read(world, cursor).map(|ev| {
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
        Seen {
            defs,
            fired,
            events,
        }
    }

    /// Starts reading the channel named by `symbol`, from its end, if it exists.
    fn watch(&mut self, world: &World, symbol: u32) {
        let Some(id) = world
            .symbol_name(Symbol(symbol))
            .and_then(|n| world.channel_id(n))
        else {
            return;
        };
        let record = &world.channel_desc(id).expect("registered").record;
        let at = record
            .fields
            .iter()
            .find(|f| f.kind == ScalarKind::Entity)
            .map(|f| f.offset as usize);
        self.channels.push((symbol, world.channel_cursor(id), at));
    }
}

/// The events after the cursor; a reader that fell behind starts at the oldest event kept.
fn read<'a>(
    world: &'a World,
    cursor: &mut EventCursor,
) -> impl Iterator<Item = luna_ecs::Event<'a>> + use<'a> {
    match world.read_events(cursor) {
        Ok(evs) => evs,
        Err(_) => world
            .read_events(cursor)
            .expect("the cursor moved to a kept event"),
    }
}
