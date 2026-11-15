+++
id = "luna_component_register"
summary = "Registers a component from a JSON descriptor `{name, size, align, fields: [{name, offset, kind, count, hint}]}`."
+++

Registers a component from a JSON descriptor `{name, size, align, fields: [{name, offset, kind, count, hint}]}` (`kind`: u8, u16, u32, u64, i8, i16, i32, i64, f32, f64, bool, entity; `count` defaults to 1). The optional `hint` says what the field's values mean: `{unit: "kg"}`, `{values: {static: 0, dynamic: 2}}`, `{flags: {contacts: 1}}`, `{color: "linear"}` or `{color: "srgb"}`, or `{symbol: true}`; one that does not fit the field is `INVALID`. Registering the same name and layout (hints included) again returns the existing id.

## Params

- `app`: The App.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `out_id`: Receives the id.
