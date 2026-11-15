+++
id = "luna_symbol_intern"
summary = "The symbol id of `name`, interned if it is new."
+++

The symbol id of `name`, interned if it is new. Ids follow first-interned order; a dotted name's parent (`status` for `status.burning`) is interned before it.

## Params

- `app`: The App.
- `name`: UTF-8 name.
- `len`: Length in bytes of the preceding pointer's data.
- `out_id`: Receives the id.
