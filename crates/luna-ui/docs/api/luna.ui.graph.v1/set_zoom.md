+++
id = "luna.ui.graph.v1.set_zoom"
summary = "Zooms graph edit `node` to `zoom`, clamped to its `zoom_min`..`zoom_max`."
+++

Zooms graph edit `node` to `zoom`, clamped to its `zoom_min`..`zoom_max`, keeping the graph point under `center` (its rect space; with `custom` 0 its centre) where it is while the graph edit shows (Godot's `set_zoom_custom` and `set_zoom`). A change emits `scroll_offset_changed` (`f0`, `f1` the scroll offset), cause api. `NOT_FOUND` if `node` is no graph edit.
