+++
id = "luna_ui_attach"
summary = "Moves `node` with its subtree under `parent`, before its child `before` (0 = last), as `luna_entity_attach` does for UI nodes."
+++

Moves `node` with its subtree under `parent`, before its child `before` (0 = last), as `luna_entity_attach` does for UI nodes. `LUNA_ERR_INVALID` when `parent` is `node` or below it, or `before` is not its child.

## Params

- `app`: The App.
- `node`: The UI node entity.
- `parent`: The parent entity.
- `before`: The sibling to insert before, or 0 for last.
