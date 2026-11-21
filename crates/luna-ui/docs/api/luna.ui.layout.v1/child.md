+++
id = "luna.ui.layout.v1.child"
summary = "Reads an arranged child's measurement and placement during a callback."
+++

Accepts the arranger callback's `node` and the zero-based `index` in its
`ArrangeInput.count`. Returns the child entity, its combined minimum, desired and
maximum sizes, and its placement including custom sizes, anchors, offsets and size
flags. During slot callbacks the maximum includes the parent's propagation rule.
The lookup returns `NOT_FOUND` outside the current arranger callback and when
`node` or `index` does not match.
