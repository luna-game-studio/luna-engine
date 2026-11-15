+++
id = "luna_capability_register"
summary = "Registers a capability served by `callback` under the open C module."
+++

Registers a capability served by `callback` under the open C module. `desc` is the descriptor JSON: `id` and `effects` (`read_only`, `mutating`, `destructive`) are required; `title`, `summary`, `description`, `keywords`, `input_schema`, `output_schema`, `idempotent`, `examples` (`[{args, note}]`) and `docs` are optional.

## Params

- `app`: The App.
- `desc`: The descriptor.
- `desc_len`: Length of `desc` in bytes.
- `callback`: Called for each chunk or invocation.
- `user_data`: Passed to the callback unchanged.
