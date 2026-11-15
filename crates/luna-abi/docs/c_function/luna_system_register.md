+++
id = "luna_system_register"
summary = "Adds a declared system to the open C module."
+++

Adds a declared system to the open C module. `desc` is the declaration as JSON, the same as hot modules register: `{name, stage, labels, before, after, terms: [{access: "entity" | "read" | "write" | "write_marked", component}], with, without, changed, reads, writes, blob_reads, blob_writes, sends, reads_events, parallel}`, every key but `name` optional (`stage` is a stage name such as `update` or `fixed`, by default `update`); components, blobs and channels (by record name) are named. Each update it runs `callback` over the chunks the query matches; their commands may write only the declared components. A non-zero callback status faults the module. Writes an id for `luna_system_remove` to `out_id`.

## Params

- `app`: The App.
- `desc`: The descriptor.
- `desc_len`: Length of `desc` in bytes.
- `callback`: Called for each chunk or invocation.
- `user_data`: Passed to the callback unchanged.
- `out_id`: Receives the id.
