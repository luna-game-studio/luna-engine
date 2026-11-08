# One status table and one naming scheme for C, hot modules and agents

C functions, host functions, API tables and capabilities share one status table (`OK`, `INVALID`, `NOT_FOUND`, `WRONG_PHASE`, `DENIED`, `CONFLICT`, `LIMIT`, `FAILED`, `PANIC`), which maps onto JSON-RPC codes for agents with the status name in the error data. Capability ids are `<area>.<verb>` or `<area>.<group>.<verb>` with the verb from a closed list checked in every module's tests; C functions follow the same shape (`luna_<area>_<verb>`); renamed ids keep an alias for one minor version. We chose this because the audit found three status tables that disagree (−1 is "null" in C and "failed" for hot modules), the same mistake reported as different codes, verb-less ids and three id shapes inside one area.

## Considered options

- **Keep each surface's codes and translate at the edges**: rejected. Every translation loses information (C capabilities' invalid arguments already became failures).
- **Free-form capability ids checked only for syntax** (today): rejected. Agents search by verb, and a closed list keeps the catalog predictable.

## Consequences

- ABI 2 changes the C and host status values once; the C header and hot SDK are regenerated.
- Adding a verb is a reviewed edit to the list.
