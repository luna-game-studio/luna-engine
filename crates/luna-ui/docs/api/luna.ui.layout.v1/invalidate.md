+++
id = "luna.ui.layout.v1.invalidate"
summary = "Schedules layout of a node whose custom inputs changed."
+++

Accepts a live `node`, returning `NOT_FOUND` for a missing entity. Use this after
changing data read by a registered measure or arranger. If a parent arranger reads
data from a child, pass the parent when those inputs change.
