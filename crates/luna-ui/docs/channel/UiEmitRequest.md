+++
id = "luna-ui::UiEmitRequest"
summary = "Asks the UI to append an event with optional payload bytes."
+++

Systems send this record during Update. The UI reads it before layout in PostUpdate, fills `seq` and `frame`, and appends a `luna-ui::UiEvent` with the request's payload. The source must exist and the kind must be a named symbol. The channel retains 8192 requests and 1 MiB of payload bytes.
