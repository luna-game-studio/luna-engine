use std::fmt;
use std::sync::Arc;

use web_time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::error::{EventLoopError, OsError};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{CustomCursor, ImePurpose, Window, WindowAttributes, WindowId};

use crate::services::Snapshot;
use crate::{Cursor, Input, Services, TextPurpose, Time, init_logging};

/// Id of the page canvas the window binds to on the web; without it a canvas is appended to `<body>`.
pub const CANVAS_ID: &str = "luna-canvas";

/// Title of the window [`PlatformApp::window_attributes`] opens by default.
pub const DEFAULT_TITLE: &str = "luna";

/// Renames the window: its title bar natively, the page's `document.title` on the web.
pub fn set_title(window: &Window, title: &str) {
    window.set_title(title);
    #[cfg(target_arch = "wasm32")]
    if let Some(document) = web_sys::window().and_then(|w| w.document()) {
        document.set_title(title);
    }
}

/// A game or engine driven by the platform event loop.
pub trait PlatformApp: 'static {
    fn window_attributes(&self) -> WindowAttributes {
        Window::default_attributes()
            .with_title(DEFAULT_TITLE)
            .with_inner_size(LogicalSize::new(1280.0, 720.0))
    }

    /// Runs once, right after the window exists.
    fn init(&mut self, _platform: &mut Platform) {}

    /// Sees every window event after `Input` has been updated from it.
    fn window_event(&mut self, _platform: &mut Platform, _event: &WindowEvent) {}

    /// Runs once per displayed frame, after `Time` has ticked.
    fn frame(&mut self, platform: &mut Platform);
}

/// What the platform hands to the app: the window, input, time and OS services.
pub struct Platform {
    window: Arc<Window>,
    input: Input,
    time: Time,
    exit: bool,
    services: Services,
    applied: Option<Snapshot>,
    #[cfg(any(target_arch = "wasm32", feature = "gamepad"))]
    gamepads: Option<gilrs::Gilrs>,
    #[cfg(target_arch = "wasm32")]
    text_bridge: Option<crate::web::TextBridge>,
    #[cfg(not(target_arch = "wasm32"))]
    a11y: accesskit_winit::Adapter,
}

impl Platform {
    /// Implements `HasWindowHandle + HasDisplayHandle` (raw-window-handle 0.6) for surface creation.
    pub fn window(&self) -> &Arc<Window> {
        &self.window
    }

    #[cfg(target_arch = "wasm32")]
    pub fn canvas(&self) -> Option<web_sys::HtmlCanvasElement> {
        use winit::platform::web::WindowExtWebSys;
        self.window.canvas()
    }

    pub fn input(&self) -> &Input {
        &self.input
    }

    pub fn input_mut(&mut self) -> &mut Input {
        &mut self.input
    }

    /// Clipboard, cursor, IME and virtual keyboard of this window; changes show after the frame.
    pub fn services(&self) -> &Services {
        &self.services
    }

    pub fn time(&self) -> &Time {
        &self.time
    }

    /// Stops the event loop after the current event.
    pub fn exit(&mut self) {
        self.exit = true;
    }
}

#[derive(Debug)]
pub enum PlatformError {
    EventLoop(EventLoopError),
    Window(OsError),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlatformError::EventLoop(e) => write!(f, "event loop failed: {e}"),
            PlatformError::Window(e) => write!(f, "window creation failed: {e}"),
        }
    }
}

impl std::error::Error for PlatformError {}

impl Platform {
    /// Applies queued input (agents, the browser text bridge) and gamepad events, so they land
    /// in order with window events.
    fn pump_input(&mut self) {
        for event in self.services.take_input() {
            self.input.apply(event);
        }
        #[cfg(any(target_arch = "wasm32", feature = "gamepad"))]
        if let Some(gilrs) = self.gamepads.as_mut() {
            crate::gamepad::poll(gilrs, &mut self.input);
        }
    }

    /// Shows changed cursor, IME and keyboard requests on the window.
    fn apply_services(&mut self, event_loop: &ActiveEventLoop) {
        let next = self.services.snapshot();
        let prev = self.applied.take();
        let window = &self.window;
        if prev.as_ref().map(|p| &p.cursor) != Some(&next.cursor) {
            match &next.cursor {
                Cursor::Shape(shape) => window.set_cursor(shape.icon()),
                Cursor::Image(i) => {
                    let (w, h, (x, y)) = (i.width, i.height, i.hotspot);
                    match CustomCursor::from_rgba(i.rgba.clone(), w, h, x, y) {
                        Ok(source) => window.set_cursor(event_loop.create_custom_cursor(source)),
                        Err(e) => log::warn!("cursor image rejected: {e}"),
                    }
                }
            }
        }
        if prev.as_ref().map(|p| p.ime) != Some(next.ime) {
            window.set_ime_allowed(next.ime.is_some());
            if let Some(ime) = next.ime {
                window.set_ime_purpose(match ime.purpose {
                    TextPurpose::Password => ImePurpose::Password,
                    _ => ImePurpose::Normal,
                });
                window.set_ime_cursor_area(
                    PhysicalPosition::new(ime.area.x, ime.area.y),
                    PhysicalSize::new(ime.area.width, ime.area.height),
                );
            }
        }
        #[cfg(target_arch = "wasm32")]
        if prev.as_ref() != Some(&next)
            && let Some(bridge) = &self.text_bridge
        {
            bridge.apply(&next);
        }
        self.applied = Some(next);
        let announcements = self.services.take_announcements();
        #[cfg(target_arch = "wasm32")]
        crate::web::announce(announcements);
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Natively announcements travel in the tree; the queue only has to drain.
            drop(announcements);
            // Taken before the adapter runs, which may call back into the services.
            let updates = self.services.take_a11y_updates();
            for update in updates {
                self.a11y.update_if_active(|| update);
            }
        }
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        self.services.release_window();
    }
}

impl From<EventLoopError> for PlatformError {
    fn from(e: EventLoopError) -> Self {
        PlatformError::EventLoop(e)
    }
}

/// Opens the window and drives `app` until it exits. Natively this blocks; on the web it
/// hands the loop to the browser and returns at once.
pub fn run(app: impl PlatformApp) -> Result<(), PlatformError> {
    init_logging();
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    #[allow(unused_mut)]
    let mut runner = Runner {
        app,
        platform: None,
        error: None,
    };

    #[cfg(not(target_arch = "wasm32"))]
    {
        event_loop.run_app(&mut runner)?;
        runner
            .error
            .map_or(Ok(()), |e| Err(PlatformError::Window(e)))
    }
    #[cfg(target_arch = "wasm32")]
    {
        use winit::platform::web::EventLoopExtWebSys;
        event_loop.spawn_app(runner);
        Ok(())
    }
}

struct Runner<A> {
    app: A,
    platform: Option<Platform>,
    error: Option<OsError>,
}

impl<A: PlatformApp> ApplicationHandler for Runner<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.platform.is_some() {
            return;
        }
        let mut attributes = with_page_canvas(self.app.window_attributes());
        // The screen-reader adapter must exist before the window is first shown.
        let visible = std::mem::replace(&mut attributes.visible, cfg!(target_arch = "wasm32"));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(e) => {
                log::error!("window creation failed: {e}");
                self.error = Some(e);
                event_loop.exit();
                return;
            }
        };
        let services = Services::for_os(&window);
        #[cfg(not(target_arch = "wasm32"))]
        let a11y = crate::a11y::adapter(event_loop, &window, &services);
        window.set_visible(visible);
        let mut platform = Platform {
            window: window.clone(),
            input: Input::default(),
            time: Time::new(Instant::now()),
            exit: false,
            #[cfg(target_arch = "wasm32")]
            text_bridge: crate::web::TextBridge::new(window.clone(), services.clone()),
            services,
            applied: None,
            #[cfg(not(target_arch = "wasm32"))]
            a11y,
            #[cfg(any(target_arch = "wasm32", feature = "gamepad"))]
            gamepads: gilrs::Gilrs::new()
                .inspect_err(|e| log::warn!("no gamepads: {e}"))
                .ok(),
        };
        self.app.init(&mut platform);
        platform.window.request_redraw();
        if platform.exit {
            event_loop.exit();
        }
        self.platform = Some(platform);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(platform) = self.platform.as_mut() else {
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        platform.a11y.process_event(&platform.window, &event);
        platform.pump_input();
        platform.input.handle_event(&event);
        self.app.window_event(platform, &event);
        match event {
            WindowEvent::CloseRequested => platform.exit = true,
            WindowEvent::RedrawRequested => {
                platform.pump_input();
                platform.time.tick(Instant::now());
                self.app.frame(platform);
                platform.apply_services(event_loop);
                platform.input.end_frame();
                platform.window.request_redraw();
            }
            _ => {}
        }
        if platform.exit {
            event_loop.exit();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn with_page_canvas(attributes: WindowAttributes) -> WindowAttributes {
    attributes
}

#[cfg(target_arch = "wasm32")]
fn with_page_canvas(attributes: WindowAttributes) -> WindowAttributes {
    use wasm_bindgen::JsCast;
    use winit::platform::web::WindowAttributesExtWebSys;

    let canvas = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id(CANVAS_ID))
        .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok());
    let append = canvas.is_none();
    attributes.with_canvas(canvas).with_append(append)
}
