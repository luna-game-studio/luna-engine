+++
id = "luna-renderer::UiDrawList"
summary = "A UI root's draw list, published by the UI module and drawn by the `ui` pass (roots by `layer`, then entity)."
+++

A UI root's draw list, published by the UI module and drawn by the `ui` pass (roots by `layer`, then entity). Its blobs hold the primitives (`luna-renderer::ui_prims`), the order list (`luna-renderer::ui_order`), transform and clip entries (`luna-renderer::ui_xforms`, `luna-renderer::ui_clips`) and the batches (`luna-renderer::ui_batches`). Every publish adds one to `version` and lists in `luna-renderer::ui_changes` what it changed, so the renderer uploads only that.
