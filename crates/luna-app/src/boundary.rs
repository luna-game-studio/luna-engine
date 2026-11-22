//! Ownership and declared access for hot and script modules. A sandboxed module also needs
//! grants to access foreign data and channels.

use luna_abi::status;
use luna_ecs::{
    BlobId, ChannelId, Component, ComponentFlags, ComponentId, DeclaredAccess, Registry,
    SystemDesc, Touched,
};

use crate::module::Foreign;
use crate::{ModuleContext, ModuleError};

/// What a module may write and send to at call time (an invoke or an exclusive API call).
#[derive(Clone, Default)]
pub struct Boundary {
    /// The components the module's registration created; it may write them even when they are
    /// output components.
    pub(crate) owned: Vec<ComponentId>,
    foreign: Option<Foreign>,
    tooling: bool,
}

impl Boundary {
    /// Whether the module may change data only through invocations.
    pub fn is_tooling(&self) -> bool {
        self.tooling
    }

    /// Why the module may not write component `id`, as the end of a sentence starting "writes".
    pub fn write_denied(&self, registry: &Registry, id: ComponentId) -> Option<String> {
        let d = registry.component_desc(id)?;
        if self.tooling {
            return Some(format!(
                "`{}`, which a tooling module may write only through an invocation",
                d.name
            ));
        }
        if d.flags.contains(ComponentFlags::MANAGED)
            || (d.flags.contains(ComponentFlags::OUTPUT) && !self.owned.contains(&id))
        {
            return Some(format!(
                "`{}`, which is written by its owner only (an output or managed component)",
                d.name
            ));
        }
        let foreign = self.foreign.as_ref()?;
        if id.0 as usize >= foreign.known_components {
            return Some(format!(
                "`{}`, which was registered after the sandbox loaded",
                d.name
            ));
        }
        let (_, owner) = foreign.components.iter().find(|(c, _)| *c == id)?;
        Some(format!(
            "`{}` of module `{owner}`, which its manifest's grants.registry_write does not list",
            d.name
        ))
    }

    /// Why the module may not write blob `id`.
    pub fn blob_write_denied(&self, registry: &Registry, id: BlobId) -> Option<String> {
        self.tooling.then(|| {
            let name = registry.blob_name(id).unwrap_or("unknown blob");
            format!("`{name}`, which a tooling module may write only through an invocation")
        })
    }

    /// Why the module may not send to `channel`, as the end of a sentence starting "sends to".
    pub fn send_denied(&self, registry: &Registry, channel: ChannelId) -> Option<String> {
        let name = &registry.channel_desc(channel)?.record.name;
        if registry.blocked_event_channel() == Some(channel) {
            return Some(format!(
                "`{name}`, whose sends are blocked during this call"
            ));
        }
        self.send_denied_by_manifest(channel, name)
    }

    fn send_denied_by_manifest(&self, channel: ChannelId, name: &str) -> Option<String> {
        if self.tooling && name != crate::InvokeRequest::NAME {
            return Some(format!(
                "`{name}`, which a tooling module may send to only through an invocation"
            ));
        }
        let foreign = self.foreign.as_ref()?;
        if name == crate::InvokeRequest::NAME {
            return Some(format!("`{name}`, which is reserved for trusted callers"));
        }
        if channel.0 as usize >= foreign.known_channels {
            return Some(format!(
                "`{name}`, which was registered after the sandbox loaded"
            ));
        }
        let (_, owner) = foreign.channels.iter().find(|(c, _)| *c == channel)?;
        Some(format!(
            "`{name}` of module `{owner}`, which its manifest's grants.send does not list"
        ))
    }

    /// The components the module's registration created.
    pub fn owned(&self) -> &[ComponentId] {
        &self.owned
    }
}

impl ModuleContext<'_> {
    /// What the loading module may write and send to at call time, given the components its
    /// registration created (`owned`). What other modules own is taken now.
    pub fn boundary(&self, owned: &[ComponentId]) -> Boundary {
        let foreign = self.foreign.clone().map(|mut foreign| {
            let [components, channels, _] = crate::app::registered(self.registry);
            foreign.known_components = components;
            foreign.known_channels = channels;
            foreign
        });
        Boundary {
            owned: owned.to_vec(),
            foreign,
            tooling: self.manifest.tooling,
        }
    }

    /// The access the module's system sees during its chunks.
    pub fn system_access(&self, desc: &SystemDesc) -> SystemAccess {
        SystemAccess::with(self.registry, desc, false, self.manifest.tooling)
    }

    /// Checks whether the loading module, having created `owned`, may declare the writes and
    /// sends in `desc`. Returns `Denied` when its manifest or the component's flags refuse them.
    pub fn check_declaration(
        &self,
        desc: &SystemDesc,
        owned: &[ComponentId],
    ) -> Result<(), ModuleError> {
        let b = self.boundary(owned);
        let declared = DeclaredAccess::of(desc);
        let registry = &*self.registry;
        let mut writes = declared
            .components
            .into_iter()
            .filter(|(_, touched)| *touched != Touched::Read)
            .map(|(id, _)| id);
        let write = writes.find_map(|id| b.write_denied(registry, id));
        let blob = || {
            declared
                .blobs
                .iter()
                .filter(|(_, touched)| *touched != Touched::Read)
                .find_map(|(id, _)| b.blob_write_denied(registry, *id))
        };
        let send = || {
            declared
                .channels
                .iter()
                .filter(|(_, touched)| *touched == Touched::Write)
                .find_map(|(ch, _)| {
                    let name = &registry.channel_desc(*ch)?.record.name;
                    b.send_denied_by_manifest(*ch, name)
                })
        };
        let why = write
            .or_else(blob)
            .map(|why| format!("writes {why}"))
            .or_else(|| send().map(|why| format!("sends to {why}")));
        match why {
            Some(why) => Err(ModuleError::Denied(format!("system `{}` {why}", desc.name))),
            None => Ok(()),
        }
    }
}

/// Reading a component, blob or channel's events.
pub const READ: u8 = 1;
/// Writing a component or blob, sending to a channel.
pub const WRITE: u8 = 2;

/// What a system's chunks may read, write and send to, built once per system from the Registry's
/// registrations and the system's declaration. Ids registered after it are unknown.
pub struct SystemAccess {
    reads_all: bool,
    parallel: bool,
    tooling: bool,
    /// Size and access bits of every registered component, by id.
    pub(crate) components: Vec<(u32, u8)>,
    /// Record size, payload bound and access bits (`WRITE` is sending) of every channel, by id.
    pub(crate) channels: Vec<(u32, u32, u8)>,
    /// Access bits of every blob name, by id.
    pub(crate) blobs: Vec<u8>,
}

impl SystemAccess {
    /// Grants what `desc` declares. A component the query writes is never readable from a
    /// chunk: other rows of it may be written meanwhile.
    pub fn new(registry: &Registry, desc: &SystemDesc) -> SystemAccess {
        Self::with(registry, desc, false, false)
    }

    /// Grants what `desc` declares, or all access allowed by the module's tooling limit if `all`.
    pub(crate) fn with(
        registry: &Registry,
        desc: &SystemDesc,
        all: bool,
        tooling: bool,
    ) -> SystemAccess {
        let base = if all && !tooling {
            READ | WRITE
        } else if all || desc.reads_all {
            READ
        } else {
            0
        };
        let mut l = SystemAccess {
            reads_all: desc.reads_all,
            parallel: desc.parallel,
            tooling,
            components: registry.components().map(|(_, d)| (d.size, base)).collect(),
            channels: (0..)
                .map_while(|i| registry.channel_desc(ChannelId(i)))
                .map(|d| {
                    let bits = if all && tooling && d.record.name == crate::InvokeRequest::NAME {
                        READ | WRITE
                    } else {
                        base
                    };
                    (d.record.size, d.payload_bytes, bits)
                })
                .collect(),
            blobs: vec![base; registry.blob_names().count()],
        };
        let declared = DeclaredAccess::of(desc);
        // The order of the passes is the rule: a component the query writes is never readable
        // from a chunk, so that pass comes last and clears what the reads granted.
        for pass in [Touched::Read, Touched::Write, Touched::QueryWrite] {
            for &(id, touched) in &declared.components {
                if touched != pass {
                    continue;
                }
                if let Some(c) = l.components.get_mut(id.0 as usize) {
                    c.1 = match touched {
                        Touched::Read => c.1 | READ,
                        Touched::Write => c.1 | READ | WRITE,
                        Touched::QueryWrite => (c.1 & !READ) | WRITE,
                    };
                }
            }
        }
        for (id, touched) in declared.blobs {
            if let Some(b) = l.blobs.get_mut(id.0 as usize) {
                *b |= match touched {
                    Touched::Read => READ,
                    Touched::QueryWrite | Touched::Write => READ | WRITE,
                };
            }
        }
        for (id, touched) in declared.channels {
            if let Some(c) = l.channels.get_mut(id.0 as usize) {
                c.2 |= match touched {
                    Touched::Read => READ,
                    Touched::QueryWrite | Touched::Write => WRITE,
                };
            }
        }
        l
    }

    /// True if the system may read every registered type, including registrations since load.
    pub fn reads_all(&self) -> bool {
        self.reads_all
    }

    /// Whether commands other than sends to the invoke request channel are denied.
    pub fn is_tooling(&self) -> bool {
        self.tooling
    }

    /// Whether the declaration lets chunks run in parallel.
    pub fn parallel(&self) -> bool {
        self.parallel
    }

    /// `NOT_FOUND` for an unregistered id, `DENIED` without the access `need`.
    fn allow<T: Copy>(entry: Option<T>, bits: impl Fn(T) -> u8, need: u8) -> Result<T, i32> {
        let e = entry.ok_or(status::NOT_FOUND)?;
        if bits(e) & need == need {
            Ok(e)
        } else {
            Err(status::DENIED)
        }
    }

    /// Component `id`'s size if the chunk may access it as `need` ([`READ`], [`WRITE`]).
    pub fn component(&self, id: u32, need: u8) -> Result<usize, i32> {
        Self::allow(self.components.get(id as usize).copied(), |c| c.1, need).map(|c| c.0 as usize)
    }

    /// Channel `id`'s record size and payload bound if the chunk may read its events
    /// ([`READ`]) or send to it ([`WRITE`]).
    pub fn channel(&self, id: u32, need: u8) -> Result<(u32, u32), i32> {
        Self::allow(self.channels.get(id as usize).copied(), |c| c.2, need).map(|c| (c.0, c.1))
    }

    /// Whether the chunk may read ([`READ`]) or set ([`WRITE`]) blob `id`.
    pub fn blob(&self, id: u32, need: u8) -> Result<(), i32> {
        Self::allow(self.blobs.get(id as usize).copied(), |b| b, need).map(|_| ())
    }
}
