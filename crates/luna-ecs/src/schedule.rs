use crate::World;

/// Fixed stages; systems in a stage run in insertion order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Runs once, on the first `run` after the system was added.
    Startup,
    First,
    PreUpdate,
    Update,
    PostUpdate,
    Render,
    Last,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SystemId(u64);

type SystemFn = Box<dyn FnMut(&mut World) + Send>;

struct System {
    id: SystemId,
    stage: Stage,
    name: String,
    run: SystemFn,
}

/// Runs systems one after another; each system gets exclusive access to the World.
#[derive(Default)]
pub struct Schedule {
    systems: Vec<System>,
    next_id: u64,
}

impl Schedule {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_system(
        &mut self,
        stage: Stage,
        name: impl Into<String>,
        run: impl FnMut(&mut World) + Send + 'static,
    ) -> SystemId {
        let id = SystemId(self.next_id);
        self.next_id += 1;
        let at = self.systems.partition_point(|s| s.stage <= stage);
        self.systems.insert(
            at,
            System {
                id,
                stage,
                name: name.into(),
                run: Box::new(run),
            },
        );
        id
    }

    pub fn remove_system(&mut self, id: SystemId) -> bool {
        let before = self.systems.len();
        self.systems.retain(|s| s.id != id);
        self.systems.len() != before
    }

    pub fn system_names(&self) -> impl Iterator<Item = (Stage, &str)> {
        self.systems.iter().map(|s| (s.stage, s.name.as_str()))
    }

    /// Runs every system once; each system run takes one tick for all its writes.
    pub fn run(&mut self, world: &mut World) {
        let startup: Vec<System> = self
            .systems
            .extract_if(.., |s| s.stage == Stage::Startup)
            .collect();
        for mut s in startup {
            world.begin_run();
            (s.run)(world);
        }
        for s in &mut self.systems {
            world.begin_run();
            (s.run)(world);
        }
        world.end_run();
    }
}
