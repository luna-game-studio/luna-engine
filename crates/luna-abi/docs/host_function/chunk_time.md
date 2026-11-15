+++
id = "chunk_time"
summary = "Inside `run_chunk`: the clock the chunk's system runs on."
+++

Inside `run_chunk`: `FixedTime`'s `dt` and `step` in the `fixed` stage, else `Time`'s `delta` and the frame count; a script's `chunk.dt` and `chunk.step`. `WRONG_PHASE` outside a chunk.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `out_dt`: Receives the time step in seconds.
- `out_step`: Receives the fixed step or the frame count.
