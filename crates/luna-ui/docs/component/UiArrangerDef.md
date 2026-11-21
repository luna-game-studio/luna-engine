+++
id = "luna-ui::UiArrangerDef"
summary = "Binds an arranger symbol to a module API's measure and slot entries."
+++

`arranger` and `api` are the symbols of the arranger and of a versioned API table.
The chunk entries `measure` and `slot` both take `ArrangeInput` with `node`,
`size`, `max`, `count`, `index`, `rtl` and `propagate_max`. Those fields describe
the parent and the number of its arranged children. The measure entry returns
`ArrangeMeasure { min, desired }`. The slot entry returns `UiRect { position, size }`
for the child at `index`. Both entries can read the arranged children through
`luna.ui.layout.v1.child`.

A linked Rust arranger registered for the same symbol takes precedence. If several
data definitions are usable, the lowest entity ID wins. Removal of the active provider
or definition returns its nodes to the built-in arranger or ordinary placement.
