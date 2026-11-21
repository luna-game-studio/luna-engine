+++
id = "luna-ui::UiMeasureDef"
summary = "Binds a widget kind to a measure entry of an enabled module's API."
+++

`kind` and `api` are the symbols of the kind and of a versioned API table. The
`entry` is a chunk entry taking `MeasureInput { node, width }` and returning
`MeasureOutput { min }`. With `height_for_width` the pass measures the node again
when its width changes. Layout uses the node's ordinary measure while the provider
is unavailable or rejects the call. A linked Rust measure registered for the same kind
takes precedence. If several data definitions are usable, the lowest entity ID wins.
