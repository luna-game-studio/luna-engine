+++
id = "luna-ui::UiArranger"
summary = "Selects the registered arranger by its `arranger` symbol."
+++

The arranger measures the node from its visible, non-top-level children in tree order,
including its parts, and supplies one slot for each of those children. Layout fits the child
into the slot using its placement. With a zero or unregistered symbol the node uses its
built-in arranger, if it has one, or ordinary placement.
