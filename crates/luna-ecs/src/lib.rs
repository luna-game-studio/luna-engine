//! Archetype ECS: POD components described by name and layout, tables per component set,
//! row-range parallel iteration inside sequentially scheduled systems.

mod change_feed;
mod commands;
mod component;
mod entity;
mod event;
mod hierarchy;
mod query;
mod registry;
mod schedule;
mod snapshot;
mod symbol;
mod table;

pub use change_feed::{ChangeFeed, ChangeLogKey, Poll};
pub use commands::Commands;
#[doc(hidden)]
pub use component::__private;
pub use component::{
    Component, ComponentDesc, ComponentFlags, ComponentId, FieldDesc, FieldHint, FieldType,
    ScalarKind, Unit,
};
pub use entity::{Entity, EntityHasher, EntityMap, EntitySet, EntityState};
pub use event::{ChannelDesc, ChannelId, Event, EventCursor, Missed};
pub use hierarchy::{Disabled, Hierarchy, Prefab};
#[doc(hidden)]
pub use query::TermPtr;
pub use query::{Access, Mut, QueryData, QueryDesc, QueryState, RawChunk};
pub use registry::{BlobId, Bundle, ChangeCursor, ChangeKind, Registry, STRUCTURAL_KEYS};
pub use schedule::{
    CORE, DeclaredAccess, FIXED_ANCHOR, FixedTime, Schedule, Stage, SystemDesc, SystemId, Time,
    Touched,
};
pub use snapshot::SNAPSHOT_FORMAT;
pub use symbol::{Symbol, name_size};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EcsError {
    LayoutMismatch(String),
    InvalidDescriptor(String),
    UnknownComponent(ComponentId),
    SizeMismatch {
        name: String,
        expected: u32,
        got: u32,
    },
    AccessConflict(ComponentId),
    UnknownChannel(ChannelId),
    /// The host temporarily blocked sends to this channel.
    ChannelSendDenied(String),
    PayloadTooLarge {
        channel: String,
        limit: u32,
        got: usize,
    },
    /// Systems' `before` / `after` constraints close a cycle; the systems in run order.
    OrderCycle(Vec<String>),
    /// The entity is not alive.
    DeadEntity(Entity),
    /// A hierarchy edit that would break the tree (a cycle, a `before` that is not a sibling).
    InvalidLink(String),
    /// A query term or a raw write targets a component only the Registry may change.
    ManagedWrite(String),
    /// Bytes that are not a Registry snapshot this engine can read, or that contradict themselves.
    InvalidSnapshot(String),
}

impl std::fmt::Display for EcsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EcsError::LayoutMismatch(n) => write!(
                f,
                "component `{n}` is already registered with a different layout"
            ),
            EcsError::InvalidDescriptor(n) => write!(
                f,
                "component descriptor `{n}` is invalid (empty name, bad align/size or field out of bounds)"
            ),
            EcsError::UnknownComponent(id) => write!(f, "component id {} is not registered", id.0),
            EcsError::SizeMismatch {
                name,
                expected,
                got,
            } => write!(f, "component `{name}` expects {expected} bytes, got {got}"),
            EcsError::AccessConflict(id) => write!(
                f,
                "component id {} is both read and written by one query",
                id.0
            ),
            EcsError::UnknownChannel(id) => {
                write!(f, "event channel id {} is not registered", id.0)
            }
            EcsError::ChannelSendDenied(name) => {
                write!(
                    f,
                    "sending to event channel `{name}` is blocked during this call"
                )
            }
            EcsError::PayloadTooLarge {
                channel,
                limit,
                got,
            } => write!(
                f,
                "event payload of {got} bytes exceeds channel `{channel}`'s {limit}-byte payload bound"
            ),
            EcsError::DeadEntity(e) => write!(f, "entity {} does not exist", e.to_bits()),
            EcsError::InvalidLink(m) => f.write_str(m),
            EcsError::ManagedWrite(n) => write!(
                f,
                "component `{n}` is managed by the Registry; only its own edits change it"
            ),
            EcsError::InvalidSnapshot(m) => write!(f, "invalid Registry snapshot: {m}"),
            EcsError::OrderCycle(names) => write!(
                f,
                "systems are ordered in a cycle: {} → {}",
                names.join(" → "),
                names[0]
            ),
        }
    }
}

impl std::error::Error for EcsError {}

/// The doc files of what the Registry registers itself, as this crate's `build.rs` lists them:
/// its docs directory's path under the docs root, with each file's path and text. None on
/// wasm32, where docs come from the pack.
#[cfg(not(target_arch = "wasm32"))]
pub const DOCS: &[(&str, &[(&str, &str)])] = include!(concat!(env!("OUT_DIR"), "/doc_files.rs"));
#[cfg(target_arch = "wasm32")]
pub const DOCS: &[(&str, &[(&str, &str)])] = &[];
