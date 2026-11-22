+++
id = "luna-app::InvokeRequest"
summary = "A queued invocation with a caller-chosen `tag`."
+++

A queued invocation with a caller-chosen `tag`. The payload is the JSON `{"id": capability, "args": {..}}`, or `{"catalog": true}` for the catalog. A trusted sequential script system can use `cx.invoke(id, args)` to return a tag and queue the request. The script host adds the caller's module name as `origin`. The MCP link adds its own name. The origin also applies to nested capability calls. The host echoes the tag in `InvokeResult.tag` after the frame.
