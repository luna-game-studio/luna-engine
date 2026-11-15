+++
id = "luna-scene::AssetResidency"
summary = "On each import's root: its payload's bytes, when it was last in use or loaded, and whether the last sweep found it in use."
+++

Written by `luna.assets` at every load and every sweep. `bytes` is the size of the payload, the blobs its import put on its tree (named, one a line, in blob `luna-scene::payload` on the root), kept while it is a stub; `last_used_ms` the time, on the clock of `luna.resource` in milliseconds, when a sweep last found it in use or it loaded; `in_use` whether the last sweep found it in use. An import that is resident and not in use is warm: it becomes a stub `idle_ms` after `last_used_ms`, unless it cannot be read back. Bookkeeping of the session: snapshots and scenes leave it out, and the next sweep writes it again.
