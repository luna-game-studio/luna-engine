# Grants apply only to sandboxed modules

Accepted 2026-11-21 in [map #538](https://github.com/luna-game-studio/luna-engine/issues/538).
Supersedes [ADR 0028](0028-grant-checks-sit-at-host-boundaries-not-on-static-modules.md).

The App checks grants when it runs third-party scripts or user-generated content in a
sandbox. The game's own scripts, native and linked hot modules, and static Rust modules
are trusted. They can work with other modules' inputs and channels without listing grants.
Native code can already access process memory. Checking its grants at the host boundary
made the same game code require different manifests depending on its build.

Ownership and declared access still govern how modules work together. Hot and script
hosts check declarations and calls for writes to managed components and foreign outputs.
The scheduler uses the declaration to determine what a system may touch. Debug builds
catch undeclared access. Static Rust modules use the Registry directly and follow the
ownership rule when authoring their systems.

Trusted callers may queue capabilities on `luna-app::InvokeRequest`. A sandboxed
module cannot send to that channel or call `script.eval`, even if its manifest opens
the channel or capability area. The host blocks the request channel for the duration
of a sandboxed invocation, including when trusted handlers serve the call.
A restore that includes the blocked channel returns `DENIED` before changing the
Registry. Every invocation on a sandboxed caller's stack must fit its grants.
For example, `ui.input.click` needs both `ui` and `platform` because it calls
`platform.input.simulate`.

`script.eval` is a debugger. It starts disabled and `ScriptSettings.eval = 1` turns
it on. It can edit Registry data, send to any channel and call all capability areas,
including module management and snapshot restoration. Recursive eval is refused.
Native execution still has a deadline and heap limit. Registry operations such as
`attach` protect managed data when an eval changes it.
