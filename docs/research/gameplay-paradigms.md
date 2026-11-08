# Research: gameplay programming paradigms across major engines

Work in progress. Sections for Godot, Unity and Overwatch are drafted; Unreal, Bevy, lightyear, Flecs, Defold and Roblox follow.

## Godot 4.7 (scenes, nodes, signals)

- Deferred signal connections go through the `MessageQueue`; immediate ones are called inline from `emit_signalp` (`core/object/object.cpp#L1178-L1290`).
- `CallQueue::flush` keeps going while calls are added during the flush (`core/object/message_queue.cpp#L224-L270`).
- GDScript reload saves every instance's properties by name and restores them into the new script (`modules/gdscript/gdscript.cpp#L2470-L2600`); GDExtension reload does the same for stored properties (`core/extension/gdextension.cpp#L924-L966`).
