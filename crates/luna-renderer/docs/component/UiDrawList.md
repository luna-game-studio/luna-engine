+++
id = "luna-renderer::UiDrawList"
summary = "A UI root's draw list, published by the UI module and drawn by the `ui` pass (roots by `layer`, then entity)."
+++

A UI root's draw list, published by the UI module and drawn by the `ui` pass (roots by `layer`, then entity). Its blobs hold the primitives (`UI_PRIMS_BLOB`), the order list (`UI_ORDER_BLOB`), transform and clip entries (`UI_XFORMS_BLOB`, `UI_CLIPS_BLOB`) and the batches (`UI_BATCHES_BLOB`). Every publish adds one to `version` and lists in `UI_CHANGES_BLOB` what it changed, so the renderer uploads only that.
