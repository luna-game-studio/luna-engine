use luna_ecs::{ChannelDesc, Component, Registry};
use serde_json::json;

luna_ecs::component! {
    /// A project file change, with its author in the record and the paths in the payload.
    pub struct ProjectFileChanged {
        #[symbol] pub author: u32,
    }
}

pub(crate) fn register(registry: &mut Registry) -> Result<(), luna_ecs::EcsError> {
    registry.register_channel(ChannelDesc {
        record: ProjectFileChanged::descriptor(),
        capacity: 128,
        payload_bytes: 64 << 10,
    })?;
    Ok(())
}

/// Reports the file that changed and the file or module reloaded, if any.
pub fn report_file_change(
    registry: &mut Registry,
    path: &str,
    author: &str,
    reloaded: Option<&str>,
) {
    let Some(channel) = registry.channel_id(ProjectFileChanged::NAME) else {
        return;
    };
    let author = registry.intern(author);
    let payload = json!({ "path": path, "reloaded": reloaded }).to_string();
    let _ = registry.send_event(channel, &author.0.to_ne_bytes(), payload.as_bytes());
}

impl crate::App {
    /// Reports a successful write to disk under its invoking module's name.
    pub fn report_file_save(&mut self, path: &str) {
        let author = self.invoke_origin.as_deref().unwrap_or("engine");
        if author != crate::invoke::AGENT_LINK_ORIGIN {
            report_file_change(&mut self.registry, path, author, None);
        }
    }
}
