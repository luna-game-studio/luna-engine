+++
id = "luna-logic::StateMachine"
summary = "A state machine instance."
+++

A state machine instance. `def` names the entity holding its `StateMachineDef`; `state` and `previous` are state symbols, `entered_step` the fixed step it entered `state`. Writing a state symbol to `next` requests that state: it is entered at the next evaluation, before any transition. A machine without a state enters its definition's initial state.
