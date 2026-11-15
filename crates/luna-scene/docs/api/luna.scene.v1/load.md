+++
id = "luna.scene.v1.load"
summary = "Spawns the binary scene held in blob `luna-scene::scene` of `source` and attaches its root under `parent` unless it is 0."
+++

Spawns the binary scene held in blob `luna-scene::scene` of `source` and attaches its root under `parent` unless it is 0; a prefab scene's entities are all tagged `luna-ecs::Prefab`. `NOT_FOUND` if `source` holds no scene, `INVALID` if the bytes are not one.
