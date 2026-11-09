//! The native screen-reader adapters: AccessKit on the main window and on each native window.
//! Their handlers run on any thread and only touch `Services`: a reader's request for its
//! window's tree, its actions as input events, its departure.

use accesskit::{ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, TreeUpdate};
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::Services;

/// The services and the window (0 the main one, else a native window's id) a reader reads.
struct Handler(Services, u64);

impl ActivationHandler for Handler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        // The UI sends the whole tree with the next frame.
        self.0.activate_a11y_in(self.1);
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
        self.0.deactivate_a11y_in(self.1);
    }
}

/// The adapter of `window` (`id` 0 the main one, else a native window's), which must not have
/// been shown yet.
pub(crate) fn adapter(
    event_loop: &ActiveEventLoop,
    window: &Window,
    services: &Services,
    id: u64,
) -> accesskit_winit::Adapter {
    let h = || Handler(services.clone(), id);
    accesskit_winit::Adapter::with_direct_handlers(event_loop, window, h(), h(), h())
}
