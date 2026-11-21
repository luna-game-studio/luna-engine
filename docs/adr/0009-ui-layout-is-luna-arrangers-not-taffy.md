# UI layout is luna's own placement and arrangers, not taffy or a Godot port

[ADR 0059](0059-basic-ui-controls-compose-on-an-open-public-surface.md) supersedes the closed
arranger set recorded here.

Layout is per-node placement (anchors, offsets, grow direction, size flags, stretch ratio, minimum and maximum size) plus a closed set of arranger components (box, grid, flow, margin, panel, center, aspect, split, scroll, foldable, tabs), each a literal port of its Godot container's algorithm, including its own pixel rounding. Measure runs bottom-up and arrange top-down by depth level, in parallel within a level, incrementally from change logs. We chose this because R10.1 needs Godot's exact behaviour (its tests compare integer rects, and each container rounds differently), while CSS engines cannot express grow directions, expand-plus-shrink alignment or Godot's grid and flow rules, and porting Godot's `Control` would bring its class hierarchy and deferred-call cascades.

## Considered options

- **taffy through its low-level traits**: rejected as the base. It stays possible later as an extra CSS arranger.
- **morphorm**: rejected. Close for stacks, nothing for anchors; it would need a fork.
- **Porting Godot's `Control` and `Container` code**: rejected by R10.1a.

## Consequences

- Height-for-width (wrapped text) is a re-measure loop within the frame instead of Godot's one-frame lag.
- Arrangers are written and tested one by one against Godot's oracles; no rounding rule is shared between them.
