use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use winit::window::CursorIcon;

use crate::InputEvent;

/// Godot's cursor shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorShape {
    Arrow,
    Ibeam,
    PointingHand,
    Cross,
    Wait,
    Busy,
    Drag,
    CanDrop,
    Forbidden,
    Vsize,
    Hsize,
    Bdiagsize,
    Fdiagsize,
    Move,
    Vsplit,
    Hsplit,
    Help,
}

impl CursorShape {
    pub const ALL: [CursorShape; 17] = [
        Self::Arrow,
        Self::Ibeam,
        Self::PointingHand,
        Self::Cross,
        Self::Wait,
        Self::Busy,
        Self::Drag,
        Self::CanDrop,
        Self::Forbidden,
        Self::Vsize,
        Self::Hsize,
        Self::Bdiagsize,
        Self::Fdiagsize,
        Self::Move,
        Self::Vsplit,
        Self::Hsplit,
        Self::Help,
    ];

    /// The system cursor shown for this shape.
    pub fn icon(self) -> CursorIcon {
        use CursorShape::*;
        match self {
            Arrow => CursorIcon::Default,
            Ibeam => CursorIcon::Text,
            PointingHand => CursorIcon::Pointer,
            Cross => CursorIcon::Crosshair,
            Wait => CursorIcon::Wait,
            Busy => CursorIcon::Progress,
            Drag => CursorIcon::Grab,
            CanDrop => CursorIcon::Grabbing,
            Forbidden => CursorIcon::NoDrop,
            Vsize => CursorIcon::NsResize,
            Hsize => CursorIcon::EwResize,
            Bdiagsize => CursorIcon::NeswResize,
            Fdiagsize => CursorIcon::NwseResize,
            Move => CursorIcon::Move,
            Vsplit => CursorIcon::RowResize,
            Hsplit => CursorIcon::ColResize,
            Help => CursorIcon::Help,
        }
    }

    /// The CSS `cursor` value the browser shows.
    pub fn css_name(self) -> &'static str {
        self.icon().name()
    }
}

/// An RGBA8 cursor picture; `hotspot` is the pixel that points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorImage {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
    pub hotspot: (u16, u16),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cursor {
    Shape(CursorShape),
    Image(CursorImage),
}

/// What a text field expects; picks the virtual keyboard layout and IME behaviour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextPurpose {
    #[default]
    Text,
    Multiline,
    Number,
    Decimal,
    Phone,
    Email,
    Password,
    Url,
}

impl TextPurpose {
    pub const ALL: [TextPurpose; 8] = [
        Self::Text,
        Self::Multiline,
        Self::Number,
        Self::Decimal,
        Self::Phone,
        Self::Email,
        Self::Password,
        Self::Url,
    ];

    /// The HTML `inputmode` that shows a matching mobile keyboard.
    pub fn input_mode(self) -> &'static str {
        match self {
            Self::Number => "numeric",
            Self::Decimal => "decimal",
            Self::Phone => "tel",
            Self::Email => "email",
            Self::Url => "url",
            Self::Text | Self::Multiline | Self::Password => "text",
        }
    }
}

/// Where the text caret is, in physical pixels from the window's top-left corner; the IME puts
/// its candidate window next to it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ImeArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Changes text input for the focused text field, in the shape of winit 0.31's `ImeRequest`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ImeRequest {
    /// A text field took focus: compose text there.
    Enable { purpose: TextPurpose, area: ImeArea },
    /// The caret moved.
    Update { area: ImeArea },
    /// The text field lost focus.
    Disable,
}

/// The text around the caret of the focused text field, so the IME can base suggestions and
/// corrections on it. `cursor` and `anchor` are byte offsets in `text` (the selection runs between
/// them; equal for a caret). Shaped like winit 0.31's `ImeSurroundingText`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImeSurrounding {
    pub text: String,
    pub cursor: usize,
    pub anchor: usize,
}

impl ImeSurrounding {
    /// The most text an IME takes (the Wayland protocol's limit).
    pub const MAX_TEXT_BYTES: usize = 4000;

    fn check(&self) -> Result<(), String> {
        if self.text.len() > Self::MAX_TEXT_BYTES {
            return Err(format!(
                "surrounding text has {} bytes, at most {} fit",
                self.text.len(),
                Self::MAX_TEXT_BYTES
            ));
        }
        for (name, at) in [("cursor", self.cursor), ("anchor", self.anchor)] {
            if !self.text.is_char_boundary(at) {
                return Err(format!("{name} {at} is not a character boundary in the text"));
            }
        }
        Ok(())
    }

    /// The selected byte range, start first.
    pub fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }
}

/// Text input of the focused text field while the IME is enabled.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImeState {
    pub purpose: TextPurpose,
    pub area: ImeArea,
}

/// The services the OS or browser gives a UI: clipboard, cursor, IME and virtual keyboard,
/// plus a queue of input to inject. `Services::default()` keeps everything in memory (the
/// headless mock); the platform loop hands out one backed by the OS. Clones share state.
#[derive(Clone, Default)]
pub struct Services(Arc<Mutex<State>>);

impl std::fmt::Debug for Services {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Services")
    }
}

struct State {
    clipboard: String,
    primary: String,
    #[cfg(not(target_arch = "wasm32"))]
    os: Option<arboard::Clipboard>,
    #[cfg(target_arch = "wasm32")]
    os: bool,
    cursor: Cursor,
    ime: Option<ImeState>,
    surrounding: Option<ImeSurrounding>,
    keyboard: Option<TextPurpose>,
    queue: Vec<InputEvent>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            clipboard: String::new(),
            primary: String::new(),
            os: Default::default(),
            cursor: Cursor::Shape(CursorShape::Arrow),
            ime: None,
            surrounding: None,
            keyboard: None,
            queue: Vec::new(),
        }
    }
}

/// What the window shows of the services; applied when it changes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Snapshot {
    pub cursor: Cursor,
    pub ime: Option<ImeState>,
    pub surrounding: Option<ImeSurrounding>,
    pub keyboard: Option<TextPurpose>,
}

impl Services {
    /// Services backed by the system clipboard (the browser's on the web).
    pub(crate) fn for_os() -> Self {
        let services = Self::default();
        #[cfg(not(target_arch = "wasm32"))]
        {
            services.state().os = arboard::Clipboard::new()
                .inspect_err(|e| log::warn!("no system clipboard, using one in memory: {e}"))
                .ok();
        }
        #[cfg(target_arch = "wasm32")]
        {
            services.state().os = true;
        }
        services
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The clipboard's text. In the browser this is the last text pasted into or copied from the
    /// page; reading the system clipboard there needs the user's permission and is refreshed in
    /// the background when the page gets focus.
    pub fn clipboard(&self) -> String {
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut state = self.state();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(os) = state.os.as_mut() {
            return os.get_text().unwrap_or_default();
        }
        state.clipboard.clone()
    }

    pub fn set_clipboard(&self, text: &str) {
        let mut state = self.state();
        state.clipboard = text.to_owned();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(os) = state.os.as_mut()
            && let Err(e) = os.set_text(text)
        {
            log::warn!("clipboard write failed: {e}");
        }
        #[cfg(target_arch = "wasm32")]
        if state.os {
            crate::web::write_clipboard(text);
        }
    }

    /// The primary selection (Linux middle-click paste). Elsewhere it lives in memory.
    pub fn primary(&self) -> String {
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut state = self.state();
        #[cfg(target_os = "linux")]
        if let Some(os) = state.os.as_mut() {
            use arboard::{GetExtLinux, LinuxClipboardKind};
            return os
                .get()
                .clipboard(LinuxClipboardKind::Primary)
                .text()
                .unwrap_or_default();
        }
        state.primary.clone()
    }

    pub fn set_primary(&self, text: &str) {
        let mut state = self.state();
        state.primary = text.to_owned();
        #[cfg(target_os = "linux")]
        if let Some(os) = state.os.as_mut() {
            use arboard::{LinuxClipboardKind, SetExtLinux};
            let set = os.set().clipboard(LinuxClipboardKind::Primary);
            if let Err(e) = set.text(text) {
                log::warn!("primary selection write failed: {e}");
            }
        }
    }

    /// Re-reads the system clipboard for a paste that no paste event brings, such as a menu's
    /// Paste item. In the browser the read is asynchronous and may ask the user for permission;
    /// [`Self::clipboard`] returns the new text once it arrives. Natively reads are always live,
    /// so this does nothing.
    pub fn refresh_clipboard(&self) {
        #[cfg(target_arch = "wasm32")]
        if self.state().os {
            crate::web::refresh_clipboard(self.clone(), true);
        }
    }

    /// Replaces the clipboard cache without writing the system clipboard: the browser's paste
    /// events land here.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn cache_clipboard(&self, text: String) {
        self.state().clipboard = text;
    }

    pub fn cursor(&self) -> Cursor {
        self.state().cursor.clone()
    }

    /// Shows a cursor shape or picture over the window. Rejects a picture whose pixel count does
    /// not match its size or whose hotspot lies outside it.
    pub fn set_cursor(&self, cursor: Cursor) -> Result<(), String> {
        if let Cursor::Image(i) = &cursor {
            let (w, h) = (i.width as usize, i.height as usize);
            if w == 0 || h == 0 || i.rgba.len() != w * h * 4 {
                return Err(format!(
                    "a {w}x{h} cursor needs {} RGBA bytes, got {}",
                    w * h * 4,
                    i.rgba.len()
                ));
            }
            if i.hotspot.0 >= i.width || i.hotspot.1 >= i.height {
                return Err(format!("hotspot {:?} is outside the cursor", i.hotspot));
            }
        }
        self.state().cursor = cursor;
        Ok(())
    }

    /// Applies an IME request. `Update` while text input is off does nothing and returns false.
    pub fn request_ime(&self, request: ImeRequest) -> bool {
        let mut state = self.state();
        match request {
            ImeRequest::Enable { purpose, area } => {
                state.ime = Some(ImeState { purpose, area });
                state.surrounding = None;
            }
            ImeRequest::Update { area } => match state.ime.as_mut() {
                Some(ime) => ime.area = area,
                None => return false,
            },
            ImeRequest::Disable => {
                state.ime = None;
                state.surrounding = None;
            }
        }
        true
    }

    /// Tells the IME the text around the caret (until it changes or the IME is disabled). Fails
    /// while the IME is off, for more than [`ImeSurrounding::MAX_TEXT_BYTES`] and for offsets
    /// that are not character boundaries. The browser text bridge holds it, so mobile keyboards
    /// can correct and recompose it; winit 0.30 has no way to pass it on natively.
    pub fn set_ime_surrounding(&self, surrounding: ImeSurrounding) -> Result<(), String> {
        surrounding.check()?;
        let mut state = self.state();
        if state.ime.is_none() {
            return Err("the IME is not enabled".into());
        }
        state.surrounding = Some(surrounding);
        Ok(())
    }

    pub fn ime_surrounding(&self) -> Option<ImeSurrounding> {
        self.state().surrounding.clone()
    }

    /// The focused text field's input state; `None` while text input is off.
    pub fn ime(&self) -> Option<ImeState> {
        self.state().ime
    }

    /// Asks for an on-screen keyboard suited to `purpose`. Does nothing where the platform has
    /// none (desktop natively).
    pub fn show_virtual_keyboard(&self, purpose: TextPurpose) {
        self.state().keyboard = Some(purpose);
    }

    pub fn hide_virtual_keyboard(&self) {
        self.state().keyboard = None;
    }

    /// The requested on-screen keyboard; `None` when hidden.
    pub fn virtual_keyboard(&self) -> Option<TextPurpose> {
        self.state().keyboard
    }

    /// Queues an input event for the next frame, as if the user had made it.
    pub fn queue_input(&self, event: InputEvent) {
        self.state().queue.push(event);
    }

    /// Takes every queued input event, oldest first.
    pub fn take_input(&self) -> Vec<InputEvent> {
        std::mem::take(&mut self.state().queue)
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        let state = self.state();
        Snapshot {
            cursor: state.cursor.clone(),
            ime: state.ime,
            surrounding: state.surrounding.clone(),
            keyboard: state.keyboard,
        }
    }
}
