+++
id = "luna-physics-module::PhysicsCacheMark"
summary = "On the `luna.physics` singleton while the module's cache was made from this Registry."
+++

On the `luna.physics` singleton while the module's cache (the physics world and its objects) was made from this Registry. It is transient, so a Registry restore drops it, and the next sync-in makes the cache again from the restored components: exactly when the singleton holds the blob `luna-physics-module::state`, otherwise cold (deterministic, with the contact cache and warm starting empty).
