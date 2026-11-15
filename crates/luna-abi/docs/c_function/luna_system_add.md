+++
id = "luna_system_add"
summary = "Adds a system to the open C module: each update it runs `callback` over the chunks `desc` matches (on worker threads if `parallel`)."
+++

Adds a system to the open C module: each update it runs `callback` over the chunks `desc` matches (on worker threads if `parallel`), then applies the recorded commands. `stage` is a `LUNA_STAGE_*` constant. Writes an id for `luna_system_remove` to `out_id`.

## Params

- `app`: The App.
- `name`: UTF-8 name.
- `name_len`: Length of `name` in bytes.
- `stage`: One of `LUNA_STAGE_*`.
- `desc`: The descriptor.
- `callback`: Called for each chunk or invocation.
- `user_data`: Passed to the callback unchanged.
- `parallel`: Run chunks on worker threads.
- `out_id`: Receives the id.
