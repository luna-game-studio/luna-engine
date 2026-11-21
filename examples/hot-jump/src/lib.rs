//! An example hot module reading input as Registry data: its fixed-step system `jump.count` reads
//! each action's `luna-platform-module::StepInput` and adds the presses of the `jump` action;
//! the capability `jump.count` returns them and the number of steps that saw the action.

use std::sync::atomic::{AtomicU32, Ordering};

use luna_abi::{Capability, Chunk, Host, HotModule, Query, System, Term, status};

/// The leading fields of `luna-platform-module::Action`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Action {
    name: u32,
    _rest: [u32; 7],
}

/// The leading fields of `luna-platform-module::StepInput`.
#[repr(C)]
#[derive(Clone, Copy)]
struct StepInput {
    pressed: u32,
    strength: f32,
    presses: u32,
    _rest: [u32; 3],
}

const COUNT_SYS: u32 = 0;
const COUNT_CAP: u32 = 0;

/// The symbol of `jump`, interned at load.
static JUMP: AtomicU32 = AtomicU32::new(u32::MAX);
static PRESSES: AtomicU32 = AtomicU32::new(0);
static STEPS: AtomicU32 = AtomicU32::new(0);

struct JumpModule;

impl HotModule for JumpModule {
    fn load(host: Host) -> Result<(), i32> {
        JUMP.store(host.intern("jump")?, Ordering::Relaxed);
        let system = System {
            name: "jump.count",
            stage: "fixed",
            query: Query {
                terms: &[
                    Term::Read("luna-platform-module::Action"),
                    Term::Read("luna-platform-module::StepInput"),
                ],
                ..Default::default()
            },
            ..Default::default()
        };
        host.register_system(&system.to_json(), COUNT_SYS)?;
        let count = Capability {
            id: "jump.count",
            title: "Jump presses",
            summary: "Presses of the jump action seen by fixed steps, and how many steps saw it.",
            description: "The module's fixed-step system reads each action's `luna-platform-module::StepInput` and adds the presses of the `jump` action, so a press counts once whether its frame ran zero, one or several fixed steps. Returns `{presses, steps}`.",
            keywords: &["jump", "input", "action"],
            effects: "read_only",
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{}}"#,
            output_schema: None,
            examples: &[("{}", "how often the player jumped")],
        };
        host.register_capability(&count.to_json(), COUNT_CAP)
    }

    fn run_chunk(system: u32, chunk: Chunk<'_>) -> Result<(), i32> {
        if system != COUNT_SYS {
            return Err(status::NOT_FOUND);
        }
        let jump = JUMP.load(Ordering::Relaxed);
        // SAFETY: the query is (Action, StepInput), laid out with these leading fields.
        let (actions, steps) = unsafe { (chunk.column::<Action>(0), chunk.column::<StepInput>(1)) };
        for (a, s) in actions.iter().zip(steps) {
            if a.name == jump {
                PRESSES.fetch_add(s.presses, Ordering::Relaxed);
                STEPS.fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    fn invoke(capability: u32, host: Host, _: &str) -> Result<(), i32> {
        if capability != COUNT_CAP {
            return Err(status::NOT_FOUND);
        }
        let (presses, steps) = (
            PRESSES.load(Ordering::Relaxed),
            STEPS.load(Ordering::Relaxed),
        );
        host.set_result(&format!(r#"{{"presses":{presses},"steps":{steps}}}"#))
    }
}

luna_abi::luna_module!(JumpModule, manifest = "luna.module");
