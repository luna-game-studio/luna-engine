+++
id = "luna-app::InvokeRequest"
summary = "A queued invocation; `ticket` is its sequence number in the channel."
+++

A queued invocation; `ticket` is its sequence number in the channel. The payload is the JSON `{"id": capability, "args": {..}}`, or `{"catalog": true}` for the catalog.
