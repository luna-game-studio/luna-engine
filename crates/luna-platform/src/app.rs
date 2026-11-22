use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use web_time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::error::{EventLoopError, OsError};
use winit::event::{DeviceEvent, DeviceId, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{CustomCursor, ImePurpose, Window, WindowAttributes, WindowId, WindowLevel};

use crate::services::Snapshot;
use crate::{
    Cursor, Input, InputEvent, NATIVE_ALWAYS_ON_TOP, NATIVE_BORDERLESS, NATIVE_NO_FOCUS,
    NATIVE_POPUP, NATIVE_RESIZABLE, NATIVE_TRANSPARENT, Services, TextPurpose, Time, WindowRequest,
    init_logging,
};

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

/// Captures the pointer for relative input, or releases it and shows the cursor again.
/// In the browser the request requires a user gesture and completes asynchronously.
pub fn capture_pointer(window: &Window, enabled: bool) -> bool {
    use winit::window::CursorGrabMode;

    if !enabled {
        let _ = window.set_cursor_grab(CursorGrabMode::None);
        window.set_cursor_visible(true);
        return false;
    }
    let grabbed = window.set_cursor_grab(CursorGrabMode::Locked);
    #[cfg(not(target_arch = "wasm32"))]
    let grabbed = grabbed.or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
    if grabbed.is_ok() {
        window.set_cursor_visible(false);
    }
    grabbed.is_ok()
}

#[cfg(target_arch = "wasm32")]
pub fn pointer_is_locked(window: &Window) -> bool {
    use winit::platform::web::WindowExtWebSys;

    window.canvas().is_some_and(|canvas| {
        canvas
            .owner_document()
            .and_then(|doc| doc.pointer_lock_element())
            .is_some_and(|element| element == **canvas)
    })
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

    /// Sees every event of the main window after `Input` has been updated from it (native
    /// windows' events reach `Input` only).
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
    /// Open native windows: their id and the request last applied.
    natives: HashMap<WindowId, (u64, WindowRequest, Arc<Window>)>,
    /// The screen-reader adapter of each open native window.
    #[cfg(not(target_arch = "wasm32"))]
    native_a11y: HashMap<WindowId, accesskit_winit::Adapter>,
    /// The window the events recorded last came from (0: the main one).
    source: u64,
    /// The window that lost the focus while no other took it yet; reported at the next frame,
    /// so focus moving between the App's windows is no focus loss.
    unfocused: Option<u64>,
    /// The window holding the keyboard focus, as last reported.
    focused: Option<u64>,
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
        let queued = self.services.take_input();
        if !queued.is_empty() {
            self.switch_window(0);
        }
        for event in queued {
            if let InputEvent::Window { window } = event {
                self.source = window;
            }
            self.input.apply(event);
        }
        #[cfg(any(target_arch = "wasm32", feature = "gamepad"))]
        if let Some(gilrs) = self.gamepads.as_mut() {
            crate::gamepad::poll(gilrs, &mut self.input);
        }
    }

    /// Records that the next events come from window `source`.
    fn switch_window(&mut self, source: u64) {
        if self.source != source {
            self.source = source;
            self.input.apply(InputEvent::Window { window: source });
        }
    }

    /// `r`'s position in physical screen pixels, when the main window knows its own.
    fn screen_position(&self, r: &WindowRequest) -> Option<PhysicalPosition<i32>> {
        let origin = self.window.inner_position().ok()?;
        let scale = self.window.scale_factor();
        let at = |o: i32, v: f32| o + (v as f64 * scale).round() as i32;
        Some(PhysicalPosition::new(
            at(origin.x, r.position[0]),
            at(origin.y, r.position[1]),
        ))
    }

    fn physical_size(&self, r: &WindowRequest) -> PhysicalSize<u32> {
        let px = |v: f32| (v as f64 * self.window.scale_factor()).round().max(1.0) as u32;
        PhysicalSize::new(px(r.size[0]), px(r.size[1]))
    }

    /// Opens, moves, resizes and closes native windows as the services ask.
    fn sync_windows(&mut self, event_loop: &ActiveEventLoop) {
        if !self.services.native_windows() {
            return;
        }
        let asked = self.services.native_window_requests();
        let before = self.natives.len();
        self.natives.retain(|_, n| asked.contains_key(&n.0));
        #[cfg(not(target_arch = "wasm32"))]
        self.native_a11y.retain(|w, _| self.natives.contains_key(w));
        let mut changed = self.natives.len() != before;
        for (&id, r) in &asked {
            let open = self.natives.values().find(|n| n.0 == id).map(|n| n.1);
            match open {
                Some(applied) if applied == *r => {}
                Some(_) => {
                    let (position, size) = (self.screen_position(r), self.physical_size(r));
                    let n = self.natives.values_mut().find(|n| n.0 == id).unwrap();
                    // shortcut: flag changes of an open window are not applied; hide and show it.
                    if let Some(p) = position {
                        n.2.set_outer_position(p);
                    }
                    let _ = n.2.request_inner_size(size);
                    n.1 = *r;
                }
                // The screen-reader adapter (only of a window that may take the system focus;
                // the others' content stays in their owner's tree) must exist before the
                // window is first shown.
                None => {
                    match event_loop.create_window(self.native_attributes(r).with_visible(false)) {
                        Ok(w) => {
                            #[cfg(not(target_arch = "wasm32"))]
                            if crate::takes_focus(r.flags) {
                                let a = crate::a11y::adapter(event_loop, &w, &self.services, id);
                                self.native_a11y.insert(w.id(), a);
                            }
                            w.set_visible(true);
                            self.natives.insert(w.id(), (id, *r, Arc::new(w)));
                            changed = true;
                        }
                        Err(e) => log::error!("native window creation failed: {e}"),
                    }
                }
            }
        }
        if changed {
            let open = self.natives.values().map(|n| (n.0, n.2.clone())).collect();
            self.services.set_open_windows(open);
        }
    }

    fn native_attributes(&self, r: &WindowRequest) -> WindowAttributes {
        let has = |f: u32| r.flags & f != 0;
        let mut a = Window::default_attributes()
            .with_title(DEFAULT_TITLE)
            .with_inner_size(self.physical_size(r))
            .with_decorations(!has(NATIVE_BORDERLESS))
            .with_resizable(has(NATIVE_RESIZABLE))
            .with_transparent(has(NATIVE_TRANSPARENT))
            .with_active(!has(NATIVE_NO_FOCUS));
        if has(NATIVE_ALWAYS_ON_TOP | NATIVE_POPUP) {
            a = a.with_window_level(WindowLevel::AlwaysOnTop);
        }
        if let Some(p) = self.screen_position(r) {
            a = a.with_position(p);
        }
        // On X11 a popup is placed exactly and leaves the keyboard focus with the main window;
        // Wayland ignores both, and its compositor places the window.
        #[cfg(target_os = "linux")]
        if has(NATIVE_POPUP) {
            use winit::platform::x11::{WindowAttributesExtX11, WindowType};
            a = a
                .with_override_redirect(true)
                .with_x11_window_type(vec![WindowType::PopupMenu]);
        }
        a
    }

    /// Shows changed cursor, IME and keyboard requests on the window.
    fn apply_services(&mut self, event_loop: &ActiveEventLoop) {
        self.sync_windows(event_loop);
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
            for (w, adapter) in &mut self.native_a11y {
                let id = self.natives[w].0;
                for update in self.services.take_a11y_updates_in(id) {
                    adapter.update_if_active(|| update);
                }
            }
        }
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        self.services.set_open_windows(HashMap::new());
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
        let a11y = crate::a11y::adapter(event_loop, &window, &services, 0);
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
            natives: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            native_a11y: HashMap::new(),
            source: 0,
            unfocused: None,
            focused: None,
        };
        self.app.init(&mut platform);
        platform.window.request_redraw();
        if platform.exit {
            event_loop.exit();
        }
        self.platform = Some(platform);
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let Some(platform) = self.platform.as_mut()
            && let DeviceEvent::MouseMotion { delta: (x, y) } = event
            && (platform.focused == Some(0) || platform.window.has_focus())
        {
            platform.switch_window(0);
            platform.input.apply(InputEvent::PointerMotion {
                dx: x as f32,
                dy: y as f32,
            });
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(platform) = self.platform.as_mut() else {
            return;
        };
        let source = match platform.natives.get(&id) {
            Some(n) => n.0,
            None if id == platform.window.id() => 0,
            None => return,
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(adapter) = platform.native_a11y.get_mut(&id) {
            adapter.process_event(&platform.natives[&id].2, &event);
        } else if source == 0 {
            platform.a11y.process_event(&platform.window, &event);
        }
        platform.pump_input();
        match event {
            // With native windows open, focus moving between the App's windows loses nothing,
            // and a window that never had the focus (X11 reports one opening) loses none.
            WindowEvent::Focused(false) if !platform.natives.is_empty() => {
                if platform.focused == Some(source) {
                    (platform.focused, platform.unfocused) = (None, Some(source));
                }
            }
            WindowEvent::Focused(true) => {
                (platform.focused, platform.unfocused) = (Some(source), None);
            }
            WindowEvent::Focused(false) => {
                platform.focused = None;
                platform.switch_window(source);
                platform.input.handle_event(&event);
            }
            WindowEvent::CloseRequested if source != 0 => {
                platform.switch_window(source);
                platform.input.apply(InputEvent::CloseRequested);
            }
            WindowEvent::RedrawRequested if source != 0 => {}
            _ => {
                platform.switch_window(source);
                platform.input.handle_event(&event);
            }
        }
        if source == 0 {
            self.app.window_event(platform, &event);
        }
        match event {
            WindowEvent::CloseRequested if source == 0 => platform.exit = true,
            WindowEvent::RedrawRequested if source == 0 => {
                platform.pump_input();
                if let Some(w) = platform.unfocused.take() {
                    platform.switch_window(w);
                    platform.input.apply(InputEvent::FocusLost);
                }
                platform.time.tick(Instant::now());
                self.app.frame(platform);
                platform.apply_services(event_loop);
                platform.input.end_frame();
                platform.source = 0;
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
