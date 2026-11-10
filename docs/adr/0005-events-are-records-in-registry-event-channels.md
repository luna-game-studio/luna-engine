# Events are records in Registry event channels, not callbacks

Everything Godot reports as a signal is appended as a POD record to a bounded, ordered event channel stored in the Registry (`luna-ecs`), and readers (Rust systems, C, hot modules, scripts, MCP) pull the records after a cursor. The UI uses channel `luna_ui::UiEvent`; any module can register its own. We chose this because callbacks are function pointers into module code, which hot-plugging forbids (modules rule 3); they re-enter modules mid-dispatch, cannot run inside parallel queries, and leave nothing for C or an agent to observe afterwards. A log written in a fixed order is deterministic for any thread count, and it is the format Godot's own tests assert (`SIGNAL_CHECK`).

## Considered options

- **Observers or triggers (Bevy observers, Godot signals)**: rejected for the reasons above. Rust game code may still register closures that a system of the same crate calls while draining the log, since closure and owner unload together.
- **Event entities spawned per event**: rejected. Archetype churn every frame and no ordering guarantee.
- **Component change detection only**: kept as a second, state-level view, but it cannot show edges such as a click that changes nothing, `item_activated` or `text_submitted`.

## Consequences

- Reactions run in the reader's own system: in the same frame for systems after the UI routing stage, otherwise in the next. Built-in widgets apply their own state changes, so this latency never affects widget behaviour.
- Readers that fall behind the bound get an explicit `Missed`, like change logs.
- Two tiers are needed to match Godot: immediate events in dispatch order, and per-frame coalesced events flushed at the end of the UI update.
