//! The native screen-reader adapter: AccessKit on the main window. Its handlers run on any
//! thread and only touch `Services`: a reader's request for the tree, its actions as input
//! events, its departure.

use accesskit::{ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, TreeUpdate};
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::Services;

struct Handler(Services);

impl ActivationHandler for Handler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        // The UI sends the whole tree with the next frame.
        self.0.activate_a11y();
        None
    }
}

impl ActionHandler for Handler {
    fn do_action(&mut self, request: ActionRequest) {
        self.0.queue_input(crate::a11y_event(request));
    }
}

impl DeactivationHandler for Handler {
    fn deactivate_accessibility(&mut self) {
        self.0.deactivate_a11y();
    }
}

/// The adapter of `window`, which must not have been shown yet.
pub(crate) fn adapter(
    event_loop: &ActiveEventLoop,
    window: &Window,
    services: &Services,
) -> accesskit_winit::Adapter {
    let h = || Handler(services.clone());
    accesskit_winit::Adapter::with_direct_handlers(event_loop, window, h(), h(), h())
}
