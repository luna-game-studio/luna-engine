# Grant checks sit where a host boundary exists, so a static module's systems are not checked

Superseded by [ADR 0058](0058-grants-apply-only-to-sandboxed-modules.md).

The `SystemDesc` a Module registers is checked against its Grants only where the Module's code
reaches the engine through a host: the Host API adapters of a Hot Module and the Script Host of a
Script Module. A static Module's systems are registered unchecked, and that stays. The line is
the boundary, not trust: a native Hot Module is trusted code (it can read any memory) and is
checked all the same, because every write it makes passes through the Host API, where a check
has something to stand on. A static Module has no such boundary: it is Rust linked into the same
binary, its Components and Systems are the engine's own crates, and `ModuleContext::registry()`
hands it `&mut Registry`. Checking the declaration it passes to `ModuleContext::system` would not
bound what that Module can do, because the same code can reach the Registry directly one line
later.

We chose this when deepening Declared Access (#222). The check is not a property of the
declaration; it is a control at a boundary, and a static Module is on the inside of that
boundary. The three places that derive access from a `SystemDesc` share one enumeration
(`DeclaredAccess::of`): the debug `Guard` that catches a system reaching past its declaration,
the chunk access table a Host or Script module is held to, and the capability check that names
the denied write. A new list on `SystemDesc` of an existing kind (components, blobs, channels) is
therefore one edit, in `DeclaredAccess::of`. A new kind of list, or a new way of touching
(`Touched`), is not: each checker compares against the variants it knows (`!= Touched::Read`,
`== Touched::Write`), so the compiler does not point at a checker that has to learn it. What is
shared is the enumeration, not a verdict: the two readings of a query write (a chunk may not read
what it writes; the guard lets a row reader through) each stay with their checker.

## Considered options

- **Check every `SystemDesc` in `ModuleContext::system`** (thread the Module's owned ids into
  the context and call `check_declaration`): rejected. It adds a load-time failure mode to the
  engine's own modules for no protection, since the Module holds `&mut Registry`.
- **Check static Modules against their Data Contract at load**: rejected as a substitute. The
  Contract is compared with what a Module registered only by `luna-app/src/testing.rs`; making
  it a load-time gate is its own decision about a manifest being authoritative, not a Grant
  check, and would break Modules that legitimately register beyond their listed contract.
- **Remove the debug `Guard` and rely on the Host-API check alone**: rejected. The Guard is what
  catches a system of any Module, static ones included, reaching a component, blob or channel it
  did not declare. It runs in debug builds only and costs nothing in release.

## Consequences

- A static Module can declare a system that writes another Module's component, or an output
  component it did not create, and the engine will not refuse it. The Registry itself refuses one
  thing from every caller: a raw write to a managed component. Who may write an output component
  is checked only at the host boundaries (`Boundary::write_denied` for Hot and Script Modules,
  the C API's own check), so a static Module is not held to it.
- A Module that loads as a static Module can fail to load as a native one: built native, its
  declarations meet the Grant check for the first time, and a write to another Module's component
  that its Manifest's `registry_write` does not list is `DENIED`. Nothing warns of this while the
  Module is static.
- The Grant machinery keeps its meaning: a Manifest's Grants describe what code behind a host
  boundary may ask for, checked at the seams where that code asks — the Host API table and the
  Script Host.
- A future effort that wants declarations enforced as data for every build must first answer
  what a static Module would be denied *of*, given it already holds the Registry.
- Script and Hot Modules keep the same derivation, so a Module cannot escape a check by being
  built as the other of those two.
