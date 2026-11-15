+++
id = "luna_ui_spawn"
summary = "Spawns a widget of `kind` (`\"control\"`) last under `parent` (0 is the screen root) and writes its entity to `out`."
+++

Spawns a widget of `kind` (`"control"`) last under `parent` (0 is the screen root) and writes its entity to `out`. `props_json` (may be empty) sets initial component fields by short component name, e.g. `{"UiPlace": {"offsets": [0, 0, 100, 30]}}`.

## Params

- `app`: The App.
- `kind`: The kind name.
- `kind_len`: Length of `kind` in bytes.
- `parent`: The parent entity.
- `props_json`: Props JSON: component fields by short component name.
- `len`: Length in bytes of the preceding pointer's data.
- `out`: Receives the result.
