+++
id = "luna.resources.v1.touch"
summary = "Marks an entry used now; `NOT_FOUND` once it was evicted."
+++

Marks entry `id` of the consumer named by symbol `consumer` used now, so idle time and the budget take it after the entries used before. A consumer touches what it uses each frame. `NOT_FOUND` once it was evicted or removed: the consumer registers it again when it uploads it again.
