+++
id = "luna-app::InvokeRequest"
summary = "A queued invocation with a caller-chosen `tag`."
+++

A queued invocation with a caller-chosen `tag`. The payload is the JSON `{"id": capability, "args": {..}}`, or `{"catalog": true}` for the catalog. A trusted sequential script system can use `cx.invoke(id, args)` to return a tag and queue the request. The host echoes it in `InvokeResult.tag` after the frame.
