+++
id = "luna.ui_import.codec.v3.encode"
summary = "Writes blob `blob` of `entity` as JSON into its blob `luna-scene::value`, in the form `decode` reads."
+++

Writes blob `blob` of `entity` as JSON into its blob `luna-scene::value`, in the form `decode` reads; for bytes that are no JSON object it writes nothing, and files hold them as they are (a string, or `{"base64": "…"}`, read without the codec). `NOT_FOUND` for another blob.
