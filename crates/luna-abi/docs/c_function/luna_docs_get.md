+++
id = "luna_docs_get"
summary = "Writes the doc entry `id` of a loaded module to `out` as JSON, as the `docs.get` capability returns it."
see_also = ["docs.get", "docs.search"]
+++

The JSON is `{entry, module, capability?, refs?}`. Search with `luna_capability_invoke` of `docs.search`.

## Params

- `app`: The App.
- `id`: The id.
- `id_len`: Length of `id` in bytes.
- `out`: Receives the JSON; release it with `luna_buf_free`.

## Errors

- `NOT_FOUND`: no loaded module documents `id`
