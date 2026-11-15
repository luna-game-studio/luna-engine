+++
id = "luna.ui_import.codec.v3.decode"
summary = "Reads the JSON in blob `luna-scene::value` of `entity` into blob `blob` there."
+++

Reads the JSON in blob `luna-scene::value` of `entity` into blob `blob` there. `luna-ui::text_args` takes a message's arguments as an object (`{"count": 3, "title": {"key": "demo.layout.physics"}}`) and holds it as that JSON. `INVALID` for JSON that is no object, `NOT_FOUND` for another blob.
