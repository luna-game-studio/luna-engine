+++
id = "luna_query_par_for_each_chunk"
summary = "Calls `callback` for disjoint chunks concurrently on worker threads, then applies each chunk's commands in row order."
+++

## Params

- `app`: The App.
- `query`: The query.
- `callback`: Called for each chunk or invocation.
- `user_data`: Passed to the callback unchanged.
