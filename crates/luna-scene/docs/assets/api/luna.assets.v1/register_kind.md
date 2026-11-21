+++
id = "luna.assets.v1.register_kind"
summary = "Makes the word named by symbol `kind` a data kind of entity files, whose root must hold the component named by symbol `component`."
+++

An entity file named `<name>.<kind>` holds TOML with a `[<kind>]` table. It loads only when its root holds the component named by symbol `component` (its full name). `scene.save` writes that table for a root with the component and requires the same file extension. The kinds are listed in blob `luna-scene::kinds` of the `luna.assets` singleton, one `kind component` per line. A later registration of the same kind replaces it. `INVALID` for a reserved or invalid extension, a component name with a space, or an extension already used by a loaded import. `NOT_FOUND` if a symbol is not interned. `luna.renderer` registers `material`, `luna.platform` `input` and `luna.ui` `theme` when `luna.assets` is loaded before them.
