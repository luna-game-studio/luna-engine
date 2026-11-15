+++
id = "luna.resources.v1.register"
summary = "Accounts the bytes an entry of a consumer holds in VRAM, under the one budget every consumer shares."
+++

Accounts `bytes` of VRAM for entry `id` of the consumer named by symbol `consumer`, used now; a live entry with that key takes the new size. An entry that crosses the budget of `luna-resource::ResourceSettings` evicts the least recently used unpinned entries of any consumer at once, this one last; each consumer takes its own back with `evicted` and frees what they held. Callable from any thread.
