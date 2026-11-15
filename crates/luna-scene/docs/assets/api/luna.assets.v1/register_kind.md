+++
id = "luna.assets.v1.register_kind"
summary = "Makes the word named by symbol `kind` a data kind of entity files, whose root must hold the component named by symbol `component`."
+++

Makes the word named by symbol `kind` a data kind of entity files, whose root must hold the component named by symbol `component` (its full name): a file whose header is `[<kind> …]` loads only when its root has that component, and `scene.save` writes a root holding it with that header. The kinds are listed in blob `luna-scene::kinds` of the `luna.assets` singleton, one `kind component` per line. A later registration of the same kind replaces it. `INVALID` for `scene` or a name with a space, `NOT_FOUND` if a symbol is not interned. `luna.renderer` registers `material`, `luna.platform` `input` and `luna.ui` `theme` when `luna.assets` is loaded before them.
