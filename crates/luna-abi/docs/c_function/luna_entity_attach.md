+++
id = "luna_entity_attach"
summary = "Makes `child` (with its subtree) a child of `parent`, in front of `before` (another child of `parent`), or last when `before` is 0."
+++

Makes `child` (with its subtree) a child of `parent`, in front of `before` (another child of `parent`), or last when `before` is 0. `LUNA_ERR_INVALID` if `parent` is `child` or below it, or `before` is not a child of `parent`.

## Params

- `app`: The App.
- `child`: The child entity.
- `parent`: The parent entity.
- `before`: The sibling to insert before, or 0 for last.
