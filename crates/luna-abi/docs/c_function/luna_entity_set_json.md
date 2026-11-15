+++
id = "luna_entity_set_json"
summary = "Sets the fields given in a JSON object; other fields keep their value."
+++

Sets the fields given in a JSON object; other fields keep their value. Inserts the component (other fields zero) if the entity does not have it.

## Params

- `app`: The App.
- `entity`: The entity id.
- `component`: The component id.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
