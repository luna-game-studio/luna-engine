+++
id = "op.module.write"
summary = "Write a module: a manifest, registrations in load, and the docs, capability and contract checks."
keywords = ["module authoring", "plugin", "extension", "new module"]
refs = ["module.list", "schedule.list", "docs.get"]
+++

A new feature that loads, unloads, reloads and is described to agents like every engine module.

1. Write the manifest: `<owner>.<area>` name, semver version, `requires`, `provides`, `uses` and
   `grants` (hot and script modules: `module.toml` in the module's directory, its `[module]`
   table naming the `library` or the `script` entry file, and a `[requires]` table from module
   name to version range).
2. In `load`, register the module's components, channels and blobs, the systems with their
   declared access, the capabilities and the API tables. Keep state in the Registry; caches rebuild
   in `load`.
3. Write the docs in the directory the manifest's `docs` names: an operation per task as
   `docs/<name>.md` (TOML front matter between `+++` lines, the goal, the steps as an ordered list,
   `## Example: <title>` sections), and a file per component, channel and API entry as
   `docs/component/<Name>.md`, `docs/channel/<Name>.md` and `docs/api/<table>/<entry>.md` (front
   matter, details, optional `## Fields`, `## Params`, `## Returns` and `## Errors` lists; types,
   statuses and versions come from the declarations). A capability's entry comes from its
   descriptor and a singleton's from what it holds; translations are entries of
   `docs/<lang>.docs.toml`. A static module's `build.rs` lists the files with
   `luna_abi::docs::embed_files` and its `docs()` embeds them with `luna_app::doc_files!`.
4. Test with `luna_app::testing::check_module`, `check_capabilities` and `check_docs` on a headless
   App.
