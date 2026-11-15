+++
id = "luna-logic::StateMachine"
summary = "A state machine instance."
+++

A state machine instance. `def` names the entity holding its `StateMachineDef`; `state` and `previous` are state symbols, `entered_step` the fixed step it entered `state`. Writing a state symbol to `next` requests that state: it is entered at the next evaluation, before any transition. A machine without a state enters its definition's initial state.

The `luna.logic` singleton: holds the app state's `luna-logic::StateMachine`, the shared `luna-logic::Rng`, and the blobs `luna-logic::state_cursors` and `luna-logic::app_state_cursors`: where `luna.logic.states` and `luna.logic.app_state` read each channel, as pairs of little-endian u64s (the symbol of the channel's record name, the sequence number of the next event to read). Being Registry data, a restored snapshot rewinds them with the machines, so a rolled-back step sees its events again.
