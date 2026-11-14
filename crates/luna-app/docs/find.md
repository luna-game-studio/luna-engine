+++
id = "op.docs.find"
summary = "Find how to do something: search the loaded modules' docs, then read an entry."
keywords = ["help", "manual", "reference", "how to"]
refs = ["docs.search", "docs.get", "module.list"]
+++

Know which capability, component or function does what you need, and how to call it.

1. Call `docs.search` with a few keywords; filter with `kind` (`capability`, `component`,
   `operation`, ...) or `module`.
2. Call `docs.get` with a hit's id. A capability's entry comes with its descriptor (input schema,
   examples); an operation's with the entries it uses.
3. Only enabled modules are documented: enable a module (`module.enable`) to see its entries.

## Example

```invoke
[{"id": "docs.search", "args": {"query": "spawn entity"}}, {"id": "docs.get", "args": {"id": "op.ecs.edit_entities"}}]
```
