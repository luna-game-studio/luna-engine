//! The invoke boundary: capability invocations queued during a frame, run after `Last`, with
//! their results posted to a channel read in the next frame.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use luna_ecs::{ChannelDesc, ChannelId, Component, Event, Registry};
use serde_json::{Value, json};

use crate::{App, CORE, CapError};

luna_ecs::component! {
    /// A queued invocation with a caller-chosen `tag`. The payload is the
    /// JSON `{"id": capability, "args": {..}}` with an optional `origin`, or `{"catalog": true}`.
    pub struct InvokeRequest {
        pub tag: u64,
    }
}

#[derive(Default)]
struct RequestPayload {
    id: Value,
    args: Value,
    origin: Option<String>,
    catalog: bool,
}

impl RequestPayload {
    const CATALOG: &str = r#"{"catalog":true}"#;

    fn from_value(request: Value) -> Self {
        let Value::Object(mut fields) = request else {
            return Self::default();
        };
        Self {
            id: fields.remove("id").unwrap_or_default(),
            args: fields.remove("args").unwrap_or_default(),
            origin: match fields.remove("origin") {
                Some(Value::String(origin)) => Some(origin),
                _ => None,
            },
            catalog: fields.remove("catalog") == Some(Value::Bool(true)),
        }
    }

    fn invocation(id: impl Into<Value>, args: Value, origin: Option<&str>) -> String {
        let mut request = json!({ "id": id.into(), "args": args });
        if let Some(origin) = origin {
            request["origin"] = json!(origin);
        }
        request.to_string()
    }
}

impl InvokeRequest {
    /// Encodes the capability and arguments with the source of the buffered invocation.
    pub fn encode_with_origin(request: Value, origin: &str) -> String {
        let request = RequestPayload::from_value(request);
        RequestPayload::invocation(request.id, request.args, Some(origin))
    }
}

luna_ecs::component! {
    /// The result of the invocation with `tag` and `status` from the status table. The payload is
    /// the JSON output when `status` is 0, else `{"message"}` (`{"unknown", "suggestions"}` for
    /// an unknown capability).
    pub struct InvokeResult {
        pub tag: u64,
        pub status: i32,
    }
}

luna_ecs::component! {
    /// On the `luna.core` singleton: the capability catalog's version as of the frame's start.
    pub struct Catalog {
        pub version: u64,
    }
}

const BOUNDS: (u32, u32) = (4096, 16 << 20);

/// The origin stamped on requests from the MCP bridge.
pub const AGENT_LINK_ORIGIN: &str = "luna.agent_link";

pub(crate) static TAGS: crate::ModuleCache<AtomicU64> = crate::ModuleCache::new();

pub(crate) fn tags() -> Arc<AtomicU64> {
    // Start above the sequence numbers used as tags by immediate queue sends.
    Arc::new(AtomicU64::new(1 << 63))
}

/// Reserves a tag for a buffered invocation, whose queue sequence is assigned on delivery.
pub fn next_invoke_tag(registry: &Registry) -> Result<u64, CapError> {
    let tags = TAGS
        .get(registry)
        .ok_or_else(|| CapError::WrongPhase("there is no App for this Registry".into()))?;
    tags.try_update(Ordering::Relaxed, Ordering::Relaxed, |tag| {
        tag.checked_add(1)
    })
    .map_err(|_| CapError::Limit("invoke tags exhausted".into()))
}

pub(crate) fn register(registry: &mut Registry) -> Result<(), luna_ecs::EcsError> {
    for record in [InvokeRequest::descriptor(), InvokeResult::descriptor()] {
        registry.register_channel(ChannelDesc {
            record,
            capacity: BOUNDS.0,
            payload_bytes: BOUNDS.1,
        })?;
    }
    registry.register::<Catalog>();
    // The clocks on the `luna.core` singleton, so systems can declare reading them.
    registry.register::<luna_ecs::Time>();
    registry.register::<luna_ecs::FixedTime>();
    Ok(())
}

fn channel(registry: &Registry, name: &str) -> ChannelId {
    registry
        .channel_id(name)
        .expect("the core module registers the invoke channels")
}

fn queue(registry: &mut Registry, payload: &str) -> Result<u64, CapError> {
    let ch = channel(registry, InvokeRequest::NAME);
    let ticket = registry.channel_cursor(ch).next;
    Ok(registry.send_event(ch, &ticket.to_ne_bytes(), payload.as_bytes())?)
}

/// Queues capability `id` with `args` to run at the invoke boundary after this frame's `Last`;
/// its [`InvokeResult`] carries the returned ticket. Fails with `LIMIT` if the arguments exceed
/// the channel's payload bound.
pub fn invoke_async(registry: &mut Registry, id: &str, args: Value) -> Result<u64, CapError> {
    queue(registry, &RequestPayload::invocation(id, args, None))
}

/// Queues a capability like [`invoke_async`], attributing it and its nested calls to `origin`.
pub fn invoke_async_from(
    registry: &mut Registry,
    id: &str,
    args: Value,
    origin: &str,
) -> Result<u64, CapError> {
    queue(
        registry,
        &RequestPayload::invocation(id, args, Some(origin)),
    )
}

/// Queues a request for the capability catalog (`{version, capabilities}`), answered like an
/// invocation.
pub fn catalog_async(registry: &mut Registry) -> Result<u64, CapError> {
    queue(registry, RequestPayload::CATALOG)
}

/// The caller's tag and result of an `InvokeResult` event.
pub fn invoke_result(event: &Event) -> (u64, Result<Value, CapError>) {
    let r = event.record;
    let at = std::mem::offset_of!(InvokeResult, status);
    let tag = u64::from_ne_bytes(r[..8].try_into().unwrap());
    let status = i32::from_ne_bytes(r[at..at + 4].try_into().unwrap());
    let payload: Value = serde_json::from_slice(event.payload).unwrap_or(Value::Null);
    if status == luna_abi::status::OK {
        return (tag, Ok(payload));
    }
    let text = |key: &str| payload[key].as_str().unwrap_or("").to_string();
    let error = match payload.get("unknown") {
        Some(_) => CapError::Unknown {
            id: text("unknown"),
            suggestions: serde_json::from_value(payload["suggestions"].clone()).unwrap_or_default(),
        },
        None => CapError::from_status(status, text("message")),
    };
    (tag, Err(error))
}

/// The catalog version the `luna.core` singleton holds; 0 before the first frame.
pub fn catalog_version(registry: &Registry) -> u64 {
    let core = registry.find_singleton(CORE);
    core.and_then(|e| registry.get::<Catalog>(e))
        .map_or(0, |c| c.version)
}

fn post(registry: &mut Registry, tag: u64, result: &Result<Value, CapError>) {
    let (status, payload) = match result {
        Ok(v) => (luna_abi::status::OK, v.clone()),
        Err(CapError::Unknown { id, suggestions }) => (
            luna_abi::status::NOT_FOUND,
            json!({ "unknown": id, "suggestions": suggestions }),
        ),
        Err(e) => (e.status(), json!({ "message": e.message() })),
    };
    let mut record = [0u8; size_of::<InvokeResult>()];
    let at = std::mem::offset_of!(InvokeResult, status);
    record[..8].copy_from_slice(&tag.to_ne_bytes());
    record[at..at + 4].copy_from_slice(&status.to_ne_bytes());
    let ch = channel(registry, InvokeResult::NAME);
    if let Err(e) = registry.send_event(ch, &record, payload.to_string().as_bytes()) {
        let e = CapError::from(e);
        let payload = json!({ "message": format!("the result does not fit: {}", e.message()) });
        record[at..at + 4].copy_from_slice(&e.status().to_ne_bytes());
        registry
            .send_event(ch, &record, payload.to_string().as_bytes())
            .expect("a short error fits the result channel");
    }
}

impl App {
    /// The origin of the current queued invocation, inherited by its nested calls.
    pub fn invocation_origin(&self) -> Option<&str> {
        self.invoke_origin.as_deref()
    }

    pub(crate) fn invoke_from(
        &mut self,
        id: &str,
        args: Value,
        origin: Option<String>,
        from_unload: bool,
    ) -> Result<Value, CapError> {
        let previous = std::mem::replace(&mut self.invoke_origin, origin);
        let result = self
            .invoke_with_grants(id, args, None, from_unload)
            .map_err(CapError::without_invocation_context);
        self.invoke_origin = previous;
        result
    }

    /// Writes the catalog version to the `luna.core` singleton when it changed.
    pub(crate) fn publish_catalog_version(&mut self) {
        let version = self.catalog_version();
        if catalog_version(&self.registry) != version {
            let core = self.registry.singleton(CORE);
            self.registry.insert(core, (Catalog { version },));
        }
    }

    /// Runs the invocations queued since the last boundary, in queue order, and posts their
    /// results. A module enabled or disabled by one takes effect before the next one runs.
    pub(crate) fn run_invocations(&mut self) {
        let requests: Vec<_> = loop {
            match self.registry.read_events(&mut self.requests) {
                Ok(events) => {
                    break events
                        .map(|e| {
                            let tag = u64::from_ne_bytes(e.record.try_into().unwrap());
                            (e.seq, tag, e.payload.to_vec())
                        })
                        .collect();
                }
                Err(m) => eprintln!("{} queued invocations were dropped unrun", m.lost),
            }
        };
        for (ticket, tag, payload) in requests {
            let request =
                RequestPayload::from_value(serde_json::from_slice(&payload).unwrap_or_default());
            let id = request.id.as_str();
            let result = if request.catalog {
                Ok(self.catalog_json())
            } else if let Some(id) = id {
                self.invoke_from(id, request.args, request.origin, false)
            } else {
                Err(CapError::InvalidArgs(
                    "an invocation needs a capability `id`".into(),
                ))
            };
            for sink in self.capabilities.sinks() {
                sink(ticket, &result);
            }
            // Any system reads the channel, a script module's among them.
            let mut result = result;
            if let Some(id) = id {
                self.capabilities.for_scripts(id, &mut result);
            }
            post(&mut self.registry, tag, &result);
        }
        self.capabilities.finish_invocations(&self.registry);
    }
}
