+++
id = "luna-ui::EventQueue"
summary = "Asks the UI to coalesce an event by source and kind."
+++

Systems send this record during Update. The UI reads it before layout and emits one event per source and kind in tree order at the end of PostUpdate. The first request supplies the cause. A request has no payload.
