+++
id = "op.logic.state_machine"
summary = "Drive an entity through states with a data-defined state machine and read its changes."
keywords = ["state machine", "fsm", "states", "transition"]
refs = [
    "luna-logic::StateMachineDef",
    "luna-logic::Transition",
    "luna-logic::StateMachine",
    "luna-logic::StateChanged",
]
+++

An entity's state changes by rules held in components, and every change is an event.

1. Spawn a `luna-logic::StateMachineDef` entity and its `luna-logic::Transition` children (from, to,
   condition: a timer fired, an event, a tag present or absent, a field compare).
2. Give the entity a `luna-logic::StateMachine` naming the definition and its start state.
3. Read the `luna-logic::StateChanged` channel (`luna.registry.events(StateChanged, since)` in
   `script.eval`); entities with `luna-logic::StateScoped` are despawned when the app leaves their
   state.
