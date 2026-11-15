+++
id = "luna.resources.v1.evicted"
summary = "The next entry of a consumer the budget or the idle time evicted, for it to free."
+++

Hands back the next entry of the consumer named by symbol `consumer` that a sweep evicted, oldest first, each once; the consumer frees what it held. `NOT_FOUND` when there is none. A consumer asks until `NOT_FOUND` each frame.
