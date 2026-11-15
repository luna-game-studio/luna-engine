+++
id = "luna.scene.codec.v3.register"
summary = "Makes the API table named by symbol `codec` the codec of the blob named by symbol `blob` in entity files."
+++

Makes the API table named by symbol `codec` the codec of the blob named by symbol `blob` in entity files. The codec table's entry 0 (`decode`) reads one value of the data model as JSON (`{"kind": "box", "half_extents": [2, 1, 2]}`) from blob `luna-scene::value` of the `luna-scene::BlobRef` entity and writes blob `blob` there; entry 1 (`encode`) writes blob `blob` there as such JSON into `luna-scene::value`, or writes nothing for bytes it has no value for, which files then hold as `{"base64": "…"}`; a `{"base64": "…"}` value is read as bytes without the codec; both are `exclusive` with output `luna-scene::Empty`. A later registration for the same blob replaces the codec. The codecs are listed in blob `luna-scene::codecs` of the `luna.scene` singleton, one `blob codec` per line. `NOT_FOUND` if a symbol is not interned.
