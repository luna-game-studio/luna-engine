//! `UiTestApp`: a headless App with `luna.ui` and a 1920 × 1080 screen at scale 1, the harness
//! UI tests (and Godot's ported tests) run in, and [`assert_events!`](crate::assert_events).

use luna_app::App;
use luna_ecs::{Component, Entity, EventCursor, World};

use crate::*;

#[doc(hidden)]
pub use luna_ecs::Entity as __Entity;

pub struct UiTestApp {
    pub app: App,
    /// The screen root.
    pub root: Entity,
    cursor: EventCursor,
    /// Events read from the channel and not yet taken by a check.
    unread: Vec<events::Received>,
}

impl Default for UiTestApp {
    fn default() -> Self {
        Self::new()
    }
}

impl UiTestApp {
    pub fn new() -> Self {
        Self::with(UiModule::default())
    }

    /// The harness with `module` as `luna.ui`.
    pub fn with(module: UiModule) -> Self {
        let mut app = App::new();
        app.add_module(module).expect("luna.ui loads");
        set_screen_size(&mut app.world, [1920.0, 1080.0], 1.0);
        let root = screen_root(&mut app.world).unwrap();
        let cursor = events::cursor(&mut app.world);
        UiTestApp {
            app,
            root,
            cursor,
            unread: Vec::new(),
        }
    }

    pub fn world(&mut self) -> &mut World {
        &mut self.app.world
    }

    /// Spawns a node of `kind` last under `parent`.
    pub fn spawn(&mut self, kind: &str, parent: Entity) -> Entity {
        spawn(&mut self.app.world, kind, Some(parent)).unwrap()
    }

    /// Runs one frame (Godot's `process(0)`).
    pub fn step(&mut self) {
        self.app.update();
    }

    /// A copy of a component of `e`; panics if it has none.
    pub fn get<T: Component>(&self, e: Entity) -> T {
        *self
            .app
            .world
            .get::<T>(e)
            .unwrap_or_else(|| panic!("entity {} has no {}", e.to_bits(), T::NAME))
    }

    pub fn get_mut<T: Component>(&mut self, e: Entity) -> &mut T {
        self.app.world.get_mut::<T>(e).unwrap()
    }

    pub fn place(&mut self, e: Entity) -> &mut UiPlace {
        self.get_mut::<UiPlace>(e)
    }

    pub fn position(&self, e: Entity) -> [f32; 2] {
        self.get::<UiRect>(e).position
    }

    pub fn size(&self, e: Entity) -> [f32; 2] {
        self.get::<UiRect>(e).size
    }

    fn pull(&mut self) {
        let read = events::read(&self.app.world, &mut self.cursor);
        self.unread
            .extend(read.expect("the test read the event log before it overflowed"));
    }

    /// Every event not yet taken, oldest first; they count as taken.
    pub fn events(&mut self) -> Vec<events::Received> {
        self.pull();
        std::mem::take(&mut self.unread)
    }

    /// The name of an interned event kind.
    pub fn kind_name(&self, kind: u32) -> String {
        let name = self.app.world.symbol_name(luna_ecs::Symbol(kind));
        name.unwrap_or("").to_string()
    }

    /// Takes the unread events whose kind is one of `kinds` and returns (kind, source) in order;
    /// other events stay unread.
    pub fn take(&mut self, kinds: &[&str]) -> Vec<(String, Entity)> {
        self.pull();
        let mut out = Vec::new();
        let mut keep = Vec::new();
        for ev in std::mem::take(&mut self.unread) {
            let name = self.kind_name(ev.0.kind);
            if kinds.contains(&name.as_str()) {
                out.push((name, ev.0.source.unwrap()));
            } else {
                keep.push(ev);
            }
        }
        self.unread = keep;
        out
    }
}

/// Checks the unread events of the listed kinds, in order, and takes them (Godot's
/// `SIGNAL_CHECK`). `assert_events!(ui, "resized", [a, b])` expects exactly two `resized` from
/// `a` then `b` (`[]` expects none); `assert_events!(ui, [("resized", a), ("sort_children", b)])`
/// checks the order across kinds.
#[macro_export]
macro_rules! assert_events {
    ($ui:expr, $kind:literal, [$($src:expr),* $(,)?]) => {{
        let got = $ui.take(&[$kind]);
        let want: Vec<(String, $crate::testing::__Entity)> = vec![$(($kind.to_string(), $src)),*];
        assert_eq!(got, want, "`{}` events", $kind);
    }};
    ($ui:expr, [$(($kind:literal, $src:expr)),* $(,)?]) => {{
        let got = $ui.take(&[$($kind),*]);
        let want: Vec<(String, $crate::testing::__Entity)> = vec![$(($kind.to_string(), $src)),*];
        assert_eq!(got, want);
    }};
}
