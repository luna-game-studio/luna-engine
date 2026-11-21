+++
id = "luna.ui.api.v1.event_queue"
summary = "Queues a payload-free event for the end of PostUpdate."
+++

The first call per source and kind supplies the cause. The UI emits one event per pair in tree order and skips sources that were despawned before the flush. A missing source returns `NOT_FOUND`. An unknown kind symbol returns `INVALID`.
