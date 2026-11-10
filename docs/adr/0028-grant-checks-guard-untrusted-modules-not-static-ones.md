# Grant checks guard untrusted modules, so a static module's systems are not checked

The `SystemDesc` a Module registers is checked against its Grants only where the Module's code
crosses into the engine as data: the Host API adapters of a Hot Module and the Script Host of a
Script Module. A static Module's systems are registered unchecked, and that stays. What a static
Module gets instead is a compiler: it is Rust linked into the same binary, its Components and
Systems are the engine's own crates, and `ModuleContext::registry()` hands it `&mut Registry`.
Checking the declaration it passes to `ModuleContext::system` would not bound what that Module
can do, because the same code can reach the Registry directly one line later.

We chose this when deepening Declared Access (#222). The review had read the missing check as a
seam that fails to hold across builds, and the ticket allowed the decision to be either way. The
check is not a property of the declaration; it is a control at a boundary, and a static Module
is on the inside of that boundary. The three places that *do* derive access from a `SystemDesc`
now share one derivation (`DeclaredAccess::of`): the debug `Guard` that catches a system
reaching past its declaration, the chunk access table a Host or Script module is held to, and
the capability check that names the denied write — so a tenth kind of declaration is still one
edit. What is shared is the enumeration, not a verdict: the two readings of a query write (a
chunk may not read what it writes; the guard lets a row reader through) each stay with their
checker.

## Considered options

- **Check every `SystemDesc` in `ModuleContext::system`** (thread the Module's owned ids into
  the context and call `check_declaration`): rejected. It adds a load-time failure mode to the
  engine's own modules for no protection, since the Module holds `&mut Registry`.
- **Check static Modules against their Data Contract at load**: rejected as a substitute. The
  Contract is compared with what a Module registered only by `luna-app/src/testing.rs`; making
  it a load-time gate is its own decision about a manifest being authoritative, not a Grant
  check, and would break Modules that legitimately register beyond their listed contract.
- **Remove the Debug `Guard` and rely on the Host-API check alone**: rejected. The Guard is what
  catches a system in *any* build reaching a component, blob or channel it did not declare, and
  it costs nothing in release.

## Consequences

- A static Module can declare a system that writes another Module's component and the engine
  will not refuse it. Ownership is still enforced where it matters for data: a write to a
  managed component or to an output the Module did not create fails in the Registry itself.
- The Grant machinery keeps its meaning: a Manifest's Grants are a description of what
  untrusted code may ask for, checked at the seams where that code asks — the Host API table and
  the Script Host.
- A future effort that wants declarations enforced as data for every build must first answer
  what a static Module would be denied *of*, given it already holds the Registry.
- Script and Hot Modules keep the same derivation, so a Module cannot escape a check by being
  built the other way.
