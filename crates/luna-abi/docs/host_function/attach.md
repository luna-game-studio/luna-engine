+++
id = "attach"
summary = "Deferred like `insert`: makes `child` (with its subtree) a child of `parent`, in front of `before` (another child of `parent`), or last when `before` is 0."
+++

Deferred like `insert`: makes `child` (with its subtree) a child of `parent`, in front of `before` (another child of `parent`), or last when `before` is 0. An edit that would put an entity under itself or names a `before` that is not a child of `parent` fails when applied; an entity despawned by then is skipped.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `child`: The child entity.
- `parent`: The parent entity.
- `before`: The sibling to insert before, or 0 for last.
