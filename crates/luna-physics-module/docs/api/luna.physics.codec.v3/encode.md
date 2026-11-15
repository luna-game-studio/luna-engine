+++
id = "luna.physics.codec.v3.encode"
summary = "Writes blob `blob` of `entity` as JSON into its blob `luna-scene::value`, in the form `decode` reads."
+++

Writes blob `blob` of `entity` as JSON into its blob `luna-scene::value`, in the form `decode` reads, numbers as the shortest decimals of their `f32`; for a shape that is not a primitive it writes nothing, and files hold its bytes (`{"base64": "…"}`, read without the codec). `INVALID` for bytes the blob cannot hold, `NOT_FOUND` for another blob.
