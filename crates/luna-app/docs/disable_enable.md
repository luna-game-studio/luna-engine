+++
id = "op.module.disable_enable"
summary = "Turn a module off and on again; modules that depend on it are suspended meanwhile."
keywords = ["module", "turn off", "pause feature", "unload"]
refs = ["module.list", "module.disable", "module.enable"]
+++

A module's systems and capabilities are gone until it is enabled again; its Registry data stays,
and its docs are still served, with `enabled: false`.

1. Find the module's name with `module.list`.
2. Call `module.disable` with it. Enabled modules that depend on it become `suspended`.
3. Call `module.enable` to load it and the modules suspended for want of it again.

## Example

```invoke
[{"id": "module.list", "args": {}}]
```
