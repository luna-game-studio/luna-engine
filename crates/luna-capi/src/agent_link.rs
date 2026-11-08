//! The agent link: makes a C-hosted App reachable by agents through the MCP bridge.

use luna::luna_agent_link::{AgentLink, DEFAULT_PORT, MODULE};

use crate::*;

/// Adds and enables the `luna.agent_link` module, which connects to the MCP bridge at
/// `ws://127.0.0.1:<port>` (`port` 0: the default, 7710) and reconnects whenever it is not
/// there; enables it again if it was disabled. Every `luna_app_update` then answers the
/// bridge's requests: they run after the frame, and their replies are sent the frame after.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_agent_link_add_module(app: *mut LunaApp, port: u16) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        if app.module(MODULE).is_some() {
            return Ok(app.enable_module(MODULE)?);
        }
        let port = if port == 0 { DEFAULT_PORT } else { port };
        Ok(app.add_module(AgentLink { port })?)
    })
}
