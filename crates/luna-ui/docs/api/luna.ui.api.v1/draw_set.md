+++
id = "luna.ui.api.v1.draw_set"
summary = "Encodes the JSON draw list in the blob on the source entity and replaces the node's custom drawing."
+++

Pass the blob id in `blob` and its entity in `source`. The blob contains a UTF-8 JSON array of drawing objects as used by the `luna-ui::UiDrawRequest` channel. An empty array clears the drawing. A malformed list returns `INVALID` and preserves the previous drawing. A missing node, blob or referenced entity returns `NOT_FOUND`.
