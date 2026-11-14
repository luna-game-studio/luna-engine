+++
id = "op.module.write"
summary = "Write a module: a manifest, registrations in load, and the docs, capability and contract checks."
keywords = ["module authoring", "plugin", "extension", "new module"]
refs = ["module.list", "schedule.list", "docs.get"]
+++

A new feature that loads, unloads, reloads and is described to agents like every engine module.

1. Write the manifest: `<owner>.<area>` name, semver version, `requires`, `provides`, `uses`,
   `contract` and `grants` (hot modules: `<stem>.luna` beside the file, `[module <name>]` with a
   `[requires <module> version=…]` section per requirement).
2. In `load`, register the contract's components, channels and blobs, the systems with their
   declared access, the capabilities and the API tables. Keep state in the Registry; caches rebuild
   in `load`.
3. Write the docs in the directory the manifest's `docs` names: an operation per task as
   `docs/<name>.md` (TOML front matter between `+++` lines, the goal, the steps as an ordered list,
   `## Example: <title>` sections) and the reference entries in `docs/*.luna` (`[docs]`, then
   `[entry <id> kind=…]` sections); a static module embeds the Markdown with
   `luna_app::doc_files!`.
4. Test with `luna_app::testing::check_module`, `check_capabilities` and `check_docs` on a headless
   App.
