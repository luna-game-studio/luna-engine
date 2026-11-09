use std::collections::{BTreeMap, HashMap};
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

impl CursorImage {
    fn check(&self) -> Result<(), String> {
        let (w, h) = (self.width as usize, self.height as usize);
        if w == 0 || h == 0 || self.rgba.len() != w * h * 4 {
            return Err(format!(
                "a {w}x{h} cursor needs {} RGBA bytes, got {}",
                w * h * 4,
                self.rgba.len()
            ));
        }
        if self.hotspot.0 >= self.width || self.hotspot.1 >= self.height {
            return Err(format!("hotspot {:?} is outside the cursor", self.hotspot));
        }
        Ok(())
    }
}

/// An RGBA8 picture, rows top to bottom, as the clipboard holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl RgbaImage {
    fn check(&self) -> Result<(), String> {
        let len = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(4));
        if self.width == 0 || self.height == 0 || len != Some(self.rgba.len()) {
            return Err(format!(
                "a {}x{} image needs width * height * 4 RGBA bytes, got {}",
                self.width,
                self.height,
                self.rgba.len()
            ));
        }
        Ok(())
    }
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

/// A native file dialog to show ([`Services::show_file_dialog`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDialogRequest {
    pub title: String,
    /// The folder it opens in.
    pub dir: String,
    /// The file name it proposes.
    pub file: String,
    /// What it picks: 0 a file, 1 files, 2 a folder, 3 a file or a folder, 4 a file to save
    /// (the UI file dialog's `FILE_MODE_*`).
    pub mode: u8,
    /// Each filter's name and its extensions without the dot.
    pub filters: Vec<(String, Vec<String>)>,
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
                return Err(format!(
                    "{name} {at} is not a character boundary in the text"
                ));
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

/// The services the OS or browser gives a UI: clipboard (text and pictures), cursor, IME and
/// virtual keyboard, opening URIs and dropped files, native file dialogs, plus a queue of input
/// to inject. `Services::default()` keeps everything in memory (the
/// headless mock); the platform loop hands out one backed by the OS. Clones share state.
#[derive(Clone, Default)]
pub struct Services(Arc<Mutex<State>>);

impl std::fmt::Debug for Services {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Services")
    }
}

struct State {
    /// Backed by the OS or browser rather than only memory.
    system: bool,
    clipboard: String,
    image: Option<RgbaImage>,
    primary: String,
    #[cfg(not(target_arch = "wasm32"))]
    os: Option<arboard::Clipboard>,
    /// Text clipboard and primary selection through the window's own Wayland connection, for
    /// compositors without a data-control protocol (GNOME), where arboard cannot reach them.
    #[cfg(target_os = "linux")]
    wayland: Option<smithay_clipboard::Clipboard>,
    cursor: Cursor,
    cursor_images: HashMap<CursorShape, CursorImage>,
    copy_text: Option<String>,
    /// Text a browser `copy` event already put on the clipboard; the write that follows skips it.
    #[cfg(target_arch = "wasm32")]
    event_copied: Option<String>,
    opened: Vec<String>,
    dropped: Vec<(String, Vec<u8>)>,
    ime: Option<ImeState>,
    surrounding: Option<ImeSurrounding>,
    keyboard: Option<TextPurpose>,
    queue: Vec<InputEvent>,
    windows: NativeWindows,
    file_dialog: Option<FileDialogRequest>,
    file_answer: Option<Option<Vec<String>>>,
    a11y: A11y,
}

/// Screen readers by OS window (0 the main one, else a native window's id), and
/// announcements for the browser's live region.
#[derive(Default)]
struct A11y {
    readers: HashMap<u64, Reader>,
    announcements: std::collections::VecDeque<(String, bool)>,
}

/// A screen reader's link to one window's tree: whether one is attached, how often it asked for
/// the whole tree, and the tree updates waiting for it.
#[derive(Default)]
struct Reader {
    active: bool,
    requests: u32,
    updates: Vec<accesskit::TreeUpdate>,
}

/// Announcements kept until the platform takes them.
const ANNOUNCEMENTS: usize = 64;

/// OS windows besides the main one: whether they open, what is asked and what is open.
#[derive(Default)]
struct NativeWindows {
    supported: bool,
    /// The scale factor the in-memory services open windows at; 0 when they open none.
    emulated: f32,
    requests: BTreeMap<u64, WindowRequest>,
    open: HashMap<u64, Arc<winit::window::Window>>,
}

/// An OS window besides the main one, as asked for: `position` from the main window's content
/// top-left corner and `size`, in the main window's logical units, and `NATIVE_*` flags.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WindowRequest {
    pub position: [f32; 2],
    pub size: [f32; 2],
    pub flags: u32,
}

/// `WindowRequest::flags`: no title bar or border.
pub const NATIVE_BORDERLESS: u32 = 1;
/// The user may resize it.
pub const NATIVE_RESIZABLE: u32 = 2;
/// Kept above other windows.
pub const NATIVE_ALWAYS_ON_TOP: u32 = 4;
/// Its clear colour may let the desktop through.
pub const NATIVE_TRANSPARENT: u32 = 8;
/// Opens without taking the keyboard focus.
pub const NATIVE_NO_FOCUS: u32 = 16;
/// A popup: a menu or tooltip-like window above its owner.
pub const NATIVE_POPUP: u32 = 32;

/// Whether an OS window asked with `flags` may take the system focus: not a popup (on X11 it
/// leaves the focus with the main window) nor one opened without the focus. Only such a window
/// gets a screen-reader tree of its own; a reader finds the others' content in their owner's.
pub fn takes_focus(flags: u32) -> bool {
    flags & (NATIVE_POPUP | NATIVE_NO_FOCUS) == 0
}

impl State {
    fn shown_cursor(&self) -> Cursor {
        match &self.cursor {
            Cursor::Shape(shape) => self
                .cursor_images
                .get(shape)
                .map_or(Cursor::Shape(*shape), |i| Cursor::Image(i.clone())),
            image => image.clone(),
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            system: false,
            clipboard: String::new(),
            image: None,
            primary: String::new(),
            #[cfg(not(target_arch = "wasm32"))]
            os: None,
            #[cfg(target_os = "linux")]
            wayland: None,
            cursor: Cursor::Shape(CursorShape::Arrow),
            cursor_images: HashMap::new(),
            copy_text: None,
            #[cfg(target_arch = "wasm32")]
            event_copied: None,
            opened: Vec::new(),
            dropped: Vec::new(),
            ime: None,
            surrounding: None,
            keyboard: None,
            queue: Vec::new(),
            windows: NativeWindows::default(),
            file_dialog: None,
            file_answer: None,
            a11y: A11y::default(),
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
    /// Services backed by the system clipboard (the browser's on the web) of `window`.
    pub(crate) fn for_os(#[allow(unused)] window: &winit::window::Window) -> Self {
        let services = Self::default();
        services.state().system = true;
        services.state().windows.supported = cfg!(not(target_arch = "wasm32"));
        #[cfg(not(target_arch = "wasm32"))]
        {
            services.state().os = arboard::Clipboard::new()
                .inspect_err(|e| log::warn!("no system clipboard, using one in memory: {e}"))
                .ok();
        }
        #[cfg(target_os = "linux")]
        {
            use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
            use wl_clipboard_rs::utils::{
                PrimarySelectionCheckError, is_primary_selection_supported,
            };
            if let Ok(handle) = window.display_handle()
                && let RawDisplayHandle::Wayland(wayland) = handle.as_raw()
                && let Err(PrimarySelectionCheckError::MissingProtocol) =
                    is_primary_selection_supported()
            {
                log::info!(
                    "the compositor has no data-control protocol; clipboard through the window"
                );
                // SAFETY: the display outlives this clipboard: the platform loop drops it with
                // `release_window` before the event loop closes the connection.
                let clipboard =
                    unsafe { smithay_clipboard::Clipboard::new(wayland.display.as_ptr()) };
                services.state().wayland = Some(clipboard);
            }
        }
        services
    }

    /// Lets go of what borrows the window's display connection, before the window closes.
    pub(crate) fn release_window(&self) {
        #[cfg(target_os = "linux")]
        {
            self.state().wayland = None;
        }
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
        #[cfg(target_os = "linux")]
        if let Some(wayland) = &state.wayland {
            return wayland.load().unwrap_or_default();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(os) = state.os.as_mut() {
            return os.get_text().unwrap_or_default();
        }
        state.clipboard.clone()
    }

    pub fn set_clipboard(&self, text: &str) {
        let mut state = self.state();
        state.clipboard = text.to_owned();
        state.image = None;
        #[cfg(target_os = "linux")]
        if let Some(wayland) = &state.wayland {
            return wayland.store(text);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(os) = state.os.as_mut()
            && let Err(e) = os.set_text(text)
        {
            log::warn!("clipboard write failed: {e}");
        }
        #[cfg(target_arch = "wasm32")]
        if state.system && state.event_copied.take().as_deref() != Some(text) {
            crate::web::write_clipboard(text);
        }
    }

    /// The clipboard's picture, if it holds one. In the browser this is the last picture pasted
    /// into or copied from the page (and read by [`Self::refresh_clipboard`]).
    pub fn clipboard_image(&self) -> Option<RgbaImage> {
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut state = self.state();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(os) = state.os.as_mut() {
            let image = os.get_image().ok()?;
            return Some(RgbaImage {
                width: image.width as u32,
                height: image.height as u32,
                rgba: image.bytes.into_owned(),
            });
        }
        state.image.clone()
    }

    /// Puts a picture on the clipboard, replacing its text. Rejects a picture whose byte count is
    /// not `width * height * 4`.
    pub fn set_clipboard_image(&self, image: RgbaImage) -> Result<(), String> {
        image.check()?;
        let mut state = self.state();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(os) = state.os.as_mut() {
            let data = arboard::ImageData {
                width: image.width as usize,
                height: image.height as usize,
                bytes: std::borrow::Cow::Borrowed(&image.rgba),
            };
            os.set_image(data)
                .map_err(|e| format!("clipboard write failed: {e}"))?;
        }
        #[cfg(target_arch = "wasm32")]
        if state.system {
            crate::web::write_clipboard_image(&image);
        }
        state.clipboard.clear();
        state.image = Some(image);
        Ok(())
    }

    /// The text a Copy or Cut would take now (the focused field's selection), or `None`. The
    /// browser's `copy` and `cut` events write it to the clipboard themselves, as Safari only
    /// lets a page write the clipboard inside them.
    pub fn set_copy_text(&self, text: Option<String>) {
        self.state().copy_text = text;
    }

    pub fn copy_text(&self) -> Option<String> {
        self.state().copy_text.clone()
    }

    /// The primary selection (Linux middle-click paste). Elsewhere it lives in memory.
    pub fn primary(&self) -> String {
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut state = self.state();
        #[cfg(target_os = "linux")]
        if let Some(wayland) = &state.wayland {
            return wayland.load_primary().unwrap_or_default();
        }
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
        if let Some(wayland) = &state.wayland {
            return wayland.store_primary(text);
        }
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
        if self.state().system {
            crate::web::refresh_clipboard(self.clone(), true);
        }
    }

    /// Replaces the clipboard cache without writing the system clipboard: the browser's paste
    /// events land here.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn cache_clipboard(&self, text: String) {
        let mut state = self.state();
        state.clipboard = text;
        state.image = None;
    }

    /// Sets the cached clipboard picture once a pasted or read picture is decoded.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn cache_clipboard_image(&self, image: Option<RgbaImage>) {
        self.state().image = image;
    }

    /// A browser `copy` or `cut` event put `text` on the clipboard.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn copied_in_event(&self, text: String) {
        let mut state = self.state();
        state.clipboard = text.clone();
        state.image = None;
        state.event_copied = Some(text);
    }

    pub fn cursor(&self) -> Cursor {
        self.state().cursor.clone()
    }

    /// Shows a cursor shape or picture over the window. Rejects a picture whose pixel count does
    /// not match its size or whose hotspot lies outside it.
    pub fn set_cursor(&self, cursor: Cursor) -> Result<(), String> {
        if let Cursor::Image(i) = &cursor {
            i.check()?;
        }
        self.state().cursor = cursor;
        Ok(())
    }

    /// Shows `image` instead of the system cursor wherever `shape` is asked for (`None` restores
    /// the system one). Rejects pictures as [`Self::set_cursor`] does.
    pub fn set_cursor_image(
        &self,
        shape: CursorShape,
        image: Option<CursorImage>,
    ) -> Result<(), String> {
        let mut state = self.state();
        match image {
            Some(image) => {
                image.check()?;
                state.cursor_images.insert(shape, image);
            }
            None => {
                state.cursor_images.remove(&shape);
            }
        }
        Ok(())
    }

    /// The custom picture of a cursor shape, if one is set.
    pub fn cursor_image(&self, shape: CursorShape) -> Option<CursorImage> {
        self.state().cursor_images.get(&shape).cloned()
    }

    /// What the window shows: the requested cursor, with a shape's custom picture in its place.
    pub fn shown_cursor(&self) -> Cursor {
        self.state().shown_cursor()
    }

    /// Opens a URI with the system's handler (a browser for `https:`, the mail program for
    /// `mailto:`, a file manager for `file:`); in the browser, in a new tab. The URI must start
    /// with a scheme and hold no control characters. In memory it is only recorded.
    pub fn open_uri(&self, uri: &str) -> Result<(), String> {
        let scheme = uri.split_once(':').map_or("", |(s, _)| s);
        let valid = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
        if !valid || uri.chars().any(char::is_control) {
            return Err(format!(
                "{uri:?} is not a URI: it needs a scheme such as https: and no control characters"
            ));
        }
        let mut state = self.state();
        if state.system {
            crate::open::open_uri(uri)?;
        }
        state.opened.push(uri.to_owned());
        Ok(())
    }

    /// Every URI opened so far, oldest first.
    pub fn opened_uris(&self) -> Vec<String> {
        self.state().opened.clone()
    }

    /// Drops files onto the window, as the browser does with the files a user drags in: keeps
    /// their bytes (replacing the last drop's) and queues one `FilesDropped` with their names.
    pub fn drop_files(&self, files: Vec<(String, Vec<u8>)>) {
        let paths = files.iter().map(|(p, _)| p.clone()).collect();
        let mut state = self.state();
        state.dropped = files;
        state.queue.push(InputEvent::FilesDropped { paths });
    }

    /// The bytes of a dropped file: kept from the last [`Self::drop_files`] (the browser's
    /// drops), else natively read from disk at `path`.
    pub fn dropped_file(&self, path: &str) -> Option<Vec<u8>> {
        let state = self.state();
        if let Some((_, bytes)) = state.dropped.iter().find(|(p, _)| p == path) {
            return Some(bytes.clone());
        }
        #[cfg(not(target_arch = "wasm32"))]
        return std::fs::read(path).ok();
        #[cfg(target_arch = "wasm32")]
        None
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

    /// Shows a native file dialog for `request`, replacing an open one, and returns whether it
    /// could: the browser has none. Natively the OS dialog runs on its own thread; in memory
    /// it waits for [`Self::answer_file_dialog`]. Poll [`Self::take_file_dialog_answer`].
    pub fn show_file_dialog(&self, request: FileDialogRequest) -> bool {
        let mut state = self.state();
        if cfg!(target_arch = "wasm32") && state.system {
            return false;
        }
        state.file_dialog = Some(request.clone());
        state.file_answer = None;
        #[cfg(not(target_arch = "wasm32"))]
        if state.system {
            crate::native_dialog::show(self.clone(), request);
        }
        true
    }

    /// The native file dialog waiting for its answer.
    pub fn file_dialog(&self) -> Option<FileDialogRequest> {
        self.state().file_dialog.clone()
    }

    /// Closes the open native file dialog with the paths picked; `None` when it was canceled.
    pub fn answer_file_dialog(&self, paths: Option<Vec<String>>) {
        let mut state = self.state();
        state.file_dialog = None;
        state.file_answer = Some(paths);
    }

    /// Takes the answer of the last native file dialog once: `Some(None)` when it was
    /// canceled, `None` while it is open and after the answer was taken.
    pub fn take_file_dialog_answer(&self) -> Option<Option<Vec<String>>> {
        self.state().file_answer.take()
    }

    /// Queues an input event for the next frame, as if the user had made it.
    pub fn queue_input(&self, event: InputEvent) {
        self.state().queue.push(event);
    }

    /// Takes every queued input event, oldest first.
    pub fn take_input(&self) -> Vec<InputEvent> {
        std::mem::take(&mut self.state().queue)
    }

    /// Whether a screen reader is attached and reads the main window's accessibility tree.
    pub fn a11y_active(&self) -> bool {
        self.a11y_active_in(0)
    }

    /// How many times a screen reader asked for the main window's whole tree; the UI sends a
    /// full tree after each new request.
    pub fn a11y_requests(&self) -> u32 {
        self.a11y_requests_in(0)
    }

    /// A screen reader attached to the main window and asks for the whole tree (the platform
    /// adapter calls this; tests call it to act as a reader).
    pub fn activate_a11y(&self) {
        self.activate_a11y_in(0);
    }

    /// The main window's screen reader went away; queued tree updates are dropped.
    pub fn deactivate_a11y(&self) {
        self.deactivate_a11y_in(0);
    }

    /// Queues a tree update for the main window's screen reader, built for request `request`
    /// (the [`Self::a11y_requests`] it answers); dropped while none is attached or once a newer
    /// request wants a whole tree again.
    pub fn update_a11y(&self, request: u32, update: accesskit::TreeUpdate) {
        self.update_a11y_in(0, request, update);
    }

    /// Takes the main window's queued tree updates, oldest first.
    pub fn take_a11y_updates(&self) -> Vec<accesskit::TreeUpdate> {
        self.take_a11y_updates_in(0)
    }

    /// Whether a screen reader reads the tree of window `window` (0 the main window, else a
    /// native window's id).
    pub fn a11y_active_in(&self, window: u64) -> bool {
        self.state()
            .a11y
            .readers
            .get(&window)
            .is_some_and(|r| r.active)
    }

    /// How many times window `window`'s reader asked for its whole tree.
    pub fn a11y_requests_in(&self, window: u64) -> u32 {
        self.state()
            .a11y
            .readers
            .get(&window)
            .map_or(0, |r| r.requests)
    }

    /// A screen reader attached to window `window` and asks for its whole tree.
    pub fn activate_a11y_in(&self, window: u64) {
        let mut state = self.state();
        let r = state.a11y.readers.entry(window).or_default();
        r.active = true;
        r.requests = r.requests.wrapping_add(1);
        r.updates.clear();
    }

    /// Window `window`'s screen reader went away; its queued tree updates are dropped.
    pub fn deactivate_a11y_in(&self, window: u64) {
        if let Some(r) = self.state().a11y.readers.get_mut(&window) {
            r.active = false;
            r.updates.clear();
        }
    }

    /// Queues a tree update for window `window`'s reader (see [`Self::update_a11y`]).
    pub fn update_a11y_in(&self, window: u64, request: u32, update: accesskit::TreeUpdate) {
        if let Some(r) = self.state().a11y.readers.get_mut(&window)
            && r.active
            && r.requests == request
        {
            r.updates.push(update);
        }
    }

    /// Takes window `window`'s queued tree updates, oldest first.
    pub fn take_a11y_updates_in(&self, window: u64) -> Vec<accesskit::TreeUpdate> {
        let mut state = self.state();
        let r = state.a11y.readers.get_mut(&window);
        r.map_or(vec![], |r| std::mem::take(&mut r.updates))
    }

    /// Queues `text` for the browser's `aria-live` region (`assertive` interrupts, else polite).
    /// Natively the platform drops them: there the accessibility tree carries announcements.
    /// The newest 64 are kept.
    pub fn announce(&self, text: &str, assertive: bool) {
        let queue = &mut self.state().a11y.announcements;
        if queue.len() == ANNOUNCEMENTS {
            queue.pop_front();
        }
        queue.push_back((text.to_owned(), assertive));
    }

    /// Takes the queued announcements, oldest first.
    pub fn take_announcements(&self) -> Vec<(String, bool)> {
        self.state().a11y.announcements.drain(..).collect()
    }

    /// Whether [`Self::set_native_windows`] opens OS windows: natively with a window, and in the
    /// in-memory services after [`Self::emulate_native_windows`]; never in the browser.
    pub fn native_windows(&self) -> bool {
        self.state().windows.supported
    }

    /// Makes the in-memory services open every asked window at once, at its asked size and
    /// scale factor `scale` (tests and headless runs).
    pub fn emulate_native_windows(&self, scale: f32) {
        let mut state = self.state();
        state.windows.supported = true;
        state.windows.emulated = scale;
    }

    /// The OS windows to keep open by id: opened, moved, resized or closed after the frame. The
    /// screen readers of windows no longer asked for go with them.
    pub fn set_native_windows(&self, requests: BTreeMap<u64, WindowRequest>) {
        let mut state = self.state();
        let readers = &mut state.a11y.readers;
        readers.retain(|&w, _| w == 0 || requests.contains_key(&w));
        state.windows.requests = requests;
    }

    pub fn native_window_requests(&self) -> BTreeMap<u64, WindowRequest> {
        self.state().windows.requests.clone()
    }

    /// Open window `id`: its size in physical pixels and its scale factor.
    pub fn native_window_size(&self, id: u64) -> Option<([u32; 2], f32)> {
        let state = self.state();
        let w = &state.windows;
        if let Some(window) = w.open.get(&id) {
            let size = window.inner_size();
            return Some(([size.width, size.height], window.scale_factor() as f32));
        }
        let r = w.requests.get(&id).filter(|_| w.emulated > 0.0)?;
        let px = r.size.map(|v| (v * w.emulated).round() as u32);
        Some((px, w.emulated))
    }

    /// OS window `id`, for drawing into it; none in the in-memory services.
    pub fn native_window(&self, id: u64) -> Option<Arc<winit::window::Window>> {
        self.state().windows.open.get(&id).cloned()
    }

    /// Records the OS windows the platform loop holds open.
    pub(crate) fn set_open_windows(&self, open: HashMap<u64, Arc<winit::window::Window>>) {
        self.state().windows.open = open;
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        let state = self.state();
        Snapshot {
            cursor: state.shown_cursor(),
            ime: state.ime,
            surrounding: state.surrounding.clone(),
            keyboard: state.keyboard,
        }
    }
}
