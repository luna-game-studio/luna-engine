+++
id = "op.assets.edit_files"
summary = "Read, change and write the project's asset files, and keep their references working."
keywords = ["asset", "file", "project", "save", "move", "check"]
refs = [
    "asset.list",
    "asset.get",
    "asset.save",
    "asset.check",
    "asset.move",
    "asset.create",
    "luna.assets.v1.load",
]
+++

The project's asset files (entity files `<name>.<kind>.toml`, import descriptions
`<source>.import.toml` and presets `<name>.preset.toml`) change through the engine, which keeps
ids, path hints and canonical form.

1. List the project's assets with `asset.list` and read one with `asset.get` (by `id` or `path`):
   its text, references and referrers.
2. Check new text with `asset.check { path, text }`, then write it with `asset.save`; a new file
   gets an id.
3. Move or rename a file with `asset.move`; references keep working by id and their path hints are
   rewritten.
4. After files moved outside the engine, `asset.check { fix: true }` scans again and rewrites stale
   path hints.
5. Load an asset by id with `luna.assets.v1` `load`, or extract an entity into a file of its own
   with `asset.create`.

## Example: List the project's imported assets by path and id

```eval
const assets = luna.invoke("asset.list", { kind: "import" });
return assets.map((a) => `${a.path} ${a.id} ${a.state}`);
```
