//! Browser backends: clipboard access and the hidden text field that receives IME composition,
//! mobile keyboard input and paste events (winit's web backend has none of these), plus file
//! drops and Ctrl + wheel zoom.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use wasm_bindgen::prelude::Closure;
use wasm_bindgen::{Clamped, JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Blob, ClipboardItem, CompositionEvent, DataTransfer, DragEvent, Event, EventTarget, File,
    HtmlCanvasElement, HtmlElement, HtmlTextAreaElement, ImageBitmap, ImageData, KeyboardEvent,
    KeyboardEventInit, OffscreenCanvas, OffscreenCanvasRenderingContext2d, WheelEvent,
};
use winit::platform::web::WindowExtWebSys;
use winit::window::Window;

use crate::services::Snapshot;
use crate::web_text::{
    Field, KeyDown, before_input, byte_to_utf16, field_edit, field_keeps, is_clipboard_shortcut,
    key_down, utf16_to_byte, wheel_magnify,
};
use crate::{Ime, InputEvent, RgbaImage, Services, TextPurpose};

/// Id of the hidden text field, for tests that drive it.
pub(crate) const TEXT_INPUT_ID: &str = "luna-text-input";

/// Writes the system clipboard in the background; browsers allow it shortly after a user
/// gesture such as the key press that asked for the copy.
pub(crate) fn write_clipboard(text: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let promise = window.navigator().clipboard().write_text(text);
    spawn_local(async move {
        if let Err(e) = JsFuture::from(promise).await {
            log::warn!("clipboard write refused: {e:?}");
        }
    });
}

fn context_2d(canvas: &OffscreenCanvas) -> Result<OffscreenCanvasRenderingContext2d, JsValue> {
    canvas
        .get_context("2d")?
        .ok_or_else(|| JsValue::from_str("no 2d canvas context"))?
        .dyn_into()
        .map_err(JsValue::from)
}

/// Writes a picture to the system clipboard as PNG in the background.
pub(crate) fn write_clipboard_image(image: &RgbaImage) {
    let image = image.clone();
    spawn_local(async move {
        let write = async {
            let window = web_sys::window().ok_or("no browser window")?;
            let canvas = OffscreenCanvas::new(image.width, image.height)?;
            let pixels = ImageData::new_with_u8_clamped_array_and_sh(
                Clamped(&image.rgba),
                image.width,
                image.height,
            )?;
            context_2d(&canvas)?.put_image_data(&pixels, 0.0, 0.0)?;
            let png = JsFuture::from(canvas.convert_to_blob()?).await?;
            let items = js_sys::Object::new();
            js_sys::Reflect::set(&items, &"image/png".into(), &png)?;
            let item = ClipboardItem::new_with_record_from_str_to_blob_promise(&items)?;
            let clipboard = window.navigator().clipboard();
            JsFuture::from(clipboard.write(&js_sys::Array::of1(&item))).await?;
            Ok::<_, JsValue>(())
        };
        if let Err(e) = write.await {
            log::warn!("clipboard image write refused: {e:?}");
        }
    });
}

/// Decodes an image file (PNG, JPEG, ...) into RGBA pixels.
async fn decode_image(blob: &Blob) -> Result<RgbaImage, JsValue> {
    let window = web_sys::window().ok_or("no browser window")?;
    let bitmap: ImageBitmap = JsFuture::from(window.create_image_bitmap_with_blob(blob)?)
        .await?
        .dyn_into()?;
    let (width, height) = (bitmap.width(), bitmap.height());
    let canvas = OffscreenCanvas::new(width, height)?;
    let context = context_2d(&canvas)?;
    context.draw_image_with_image_bitmap(&bitmap, 0.0, 0.0)?;
    let pixels = context.get_image_data(0.0, 0.0, width as f64, height as f64)?;
    Ok(RgbaImage {
        width,
        height,
        rgba: pixels.data().0,
    })
}

/// Caches the picture of a paste once it is decoded.
fn cache_pasted_image(services: &Services, data: &DataTransfer) {
    let files = data.files();
    let image = (0..files.as_ref().map_or(0, |f| f.length()))
        .filter_map(|i| files.as_ref()?.get(i))
        .find(|f| f.type_().starts_with("image/"));
    if let Some(file) = image {
        let services = services.clone();
        spawn_local(async move {
            match decode_image(&file).await {
                Ok(image) => services.cache_clipboard_image(Some(image)),
                Err(e) => log::warn!("pasted picture unreadable: {e:?}"),
            }
        });
    }
}

/// Reads the system clipboard (text and a PNG picture) into the cache in the background.
/// Without `ask`, it reads only if the page already has permission, so no prompt appears.
/// Ids of the `aria-live` regions announcements go to (polite, assertive).
pub(crate) const LIVE_IDS: [&str; 2] = ["luna-live-polite", "luna-live-assertive"];

/// Reads `announcements` out through the page's live regions, made on first use: visually
/// hidden elements whose text screen readers speak when it changes.
pub(crate) fn announce(announcements: Vec<(String, bool)>) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    for (text, assertive) in announcements {
        let id = LIVE_IDS[assertive as usize];
        let region = document.get_element_by_id(id).or_else(|| {
            let e = document.create_element("div").ok()?;
            e.set_id(id);
            e.set_attribute("aria-live", ["polite", "assertive"][assertive as usize])
                .ok()?;
            e.set_attribute("aria-atomic", "true").ok()?;
            e.set_attribute(
                "style",
                "position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0);",
            )
            .ok()?;
            document.body()?.append_child(&e).ok()?;
            Some(e)
        });
        // The same text again is a new announcement only after the region changed.
        if let Some(region) = region {
            region.set_text_content(None);
            region.set_text_content(Some(&text));
        }
    }
}

pub(crate) fn refresh_clipboard(services: Services, ask: bool) {
    spawn_local(async move {
        let Some(window) = web_sys::window() else {
            return;
        };
        let navigator = window.navigator();
        if !ask {
            let query = js_sys::Object::new();
            let _ = js_sys::Reflect::set(&query, &"name".into(), &"clipboard-read".into());
            let Ok(promise) = navigator.permissions().and_then(|p| p.query(&query)) else {
                return;
            };
            let granted = JsFuture::from(promise)
                .await
                .ok()
                .and_then(|s| s.dyn_into::<web_sys::PermissionStatus>().ok())
                .is_some_and(|s| s.state() == web_sys::PermissionState::Granted);
            if !granted {
                return;
            }
        }
        let items = match JsFuture::from(navigator.clipboard().read()).await {
            Ok(items) => js_sys::Array::from(&items),
            Err(e) => return log::warn!("clipboard read refused: {e:?}"),
        };
        let (mut text, mut image) = (String::new(), None);
        for item in items.iter() {
            let item: ClipboardItem = item.unchecked_into();
            let types = item.types();
            let blob = |kind: &str| {
                let found = types.includes(&kind.into(), 0);
                found.then(|| JsFuture::from(item.get_type(kind)))
            };
            if let Some(blob) = blob("text/plain")
                && let Ok(blob) = blob.await
            {
                let read = JsFuture::from(blob.unchecked_into::<Blob>().text()).await;
                text = read.ok().and_then(|t| t.as_string()).unwrap_or_default();
            }
            if let Some(blob) = blob("image/png")
                && let Ok(blob) = blob.await
            {
                image = decode_image(blob.unchecked_ref()).await.ok();
            }
        }
        services.cache_clipboard(text);
        services.cache_clipboard_image(image);
    });
}

fn listen<E: JsCast>(target: &EventTarget, kind: &str, capture: bool, f: impl FnMut(E) + 'static) {
    let mut f = f;
    let closure = Closure::<dyn FnMut(Event)>::new(move |e: Event| f(e.unchecked_into()));
    let _ = target.add_event_listener_with_callback_and_bool(
        kind,
        closure.as_ref().unchecked_ref(),
        capture,
    );
    // The bridge lives as long as the page.
    closure.forget();
}

/// The text field's content and selection in bytes.
fn read_field(field: &HtmlTextAreaElement) -> Field {
    let text = field.value();
    let at = |o: Result<Option<u32>, _>| {
        utf16_to_byte(&text, o.ok().flatten().unwrap_or(u32::MAX) as usize)
    };
    let (start, end) = (at(field.selection_start()), at(field.selection_end()));
    Field { text, start, end }
}

/// A hidden `<textarea>` that has focus while a text field wants text. It turns composition,
/// `beforeinput` and paste events into input events, and hands ordinary key presses to the
/// canvas so winit reports them as usual. While the engine gives surrounding text, the field
/// holds it with the selection, and edits the IME or keyboard make there come back as
/// delete-surrounding and commit events.
pub(crate) struct TextBridge {
    textarea: HtmlTextAreaElement,
    canvas: HtmlCanvasElement,
    active: Rc<Cell<bool>>,
    composing: Rc<Cell<bool>>,
    /// The surrounding text as last written to (or read back from) the field.
    synced: Rc<RefCell<Option<Field>>>,
}

impl TextBridge {
    pub(crate) fn new(window: Arc<Window>, services: Services) -> Option<Self> {
        let canvas = window.canvas()?;
        // Touches on the canvas are the game's: no browser scrolling or zooming.
        let _ = canvas.style().set_property("touch-action", "none");
        let document = web_sys::window()?.document()?;
        let textarea: HtmlTextAreaElement =
            document.create_element("textarea").ok()?.dyn_into().ok()?;
        textarea.set_id(TEXT_INPUT_ID);
        for (name, value) in [
            ("autocomplete", "off"),
            ("autocorrect", "off"),
            ("autocapitalize", "off"),
            ("spellcheck", "false"),
            ("tabindex", "-1"),
            ("aria-hidden", "true"),
            ("inputmode", "none"),
            // 16 px keeps iOS from zooming in on focus.
            (
                "style",
                "position:fixed;left:0;top:0;width:1px;height:1px;opacity:0;border:0;padding:0;\
                 margin:0;outline:none;resize:none;overflow:hidden;caret-color:transparent;\
                 font-size:16px;pointer-events:none",
            ),
        ] {
            let _ = textarea.set_attribute(name, value);
        }
        document.body()?.append_child(&textarea).ok()?;

        let composing = Rc::new(Cell::new(false));
        let active = Rc::new(Cell::new(false));
        let synced: Rc<RefCell<Option<Field>>> = Rc::default();
        // The field when the composition started; the composition is what changed since.
        let base: Rc<RefCell<Field>> = Rc::default();
        let target: &EventTarget = textarea.as_ref();

        let canvas_target = canvas.clone();
        listen(target, "keydown", false, {
            let composing = composing.clone();
            move |e: KeyboardEvent| {
                let decision = key_down(
                    &e.key(),
                    e.key_code(),
                    e.is_composing() || composing.get(),
                    e.ctrl_key(),
                    e.meta_key(),
                );
                if let KeyDown::Forward { prevent } = decision {
                    if prevent {
                        e.prevent_default();
                    }
                    forward(&canvas_target, &e);
                }
            }
        });
        let canvas_target = canvas.clone();
        listen(target, "keyup", false, move |e: KeyboardEvent| {
            forward(&canvas_target, &e)
        });
        listen(target, "compositionstart", false, {
            let (composing, services) = (composing.clone(), services.clone());
            let (base, field) = (base.clone(), textarea.clone());
            move |_: CompositionEvent| {
                composing.set(true);
                *base.borrow_mut() = read_field(&field);
                services.queue_input(InputEvent::Ime(Ime::Start));
            }
        });
        listen(target, "input", false, {
            let (composing, services, field) =
                (composing.clone(), services.clone(), textarea.clone());
            let (base, synced) = (base.clone(), synced.clone());
            move |_: web_sys::InputEvent| {
                let now = read_field(&field);
                if composing.get() {
                    let base = base.borrow();
                    let edit = field_edit(&base, &now.text);
                    let at = base.start - edit.before;
                    let inside = |b: usize| b.saturating_sub(at).min(edit.text.len());
                    let cursor = Some((inside(now.start), inside(now.end)));
                    let text = edit.text;
                    services.queue_input(InputEvent::Ime(Ime::Preedit { text, cursor }));
                    return;
                }
                let mut synced = synced.borrow_mut();
                let Some(old) = synced.as_ref() else {
                    field.set_value("");
                    return;
                };
                let selected = old.start != old.end;
                for event in field_edit(old, &now.text).events(selected) {
                    services.queue_input(event);
                }
                *synced = Some(now);
            }
        });
        listen(target, "compositionend", false, {
            let (composing, services, field) =
                (composing.clone(), services.clone(), textarea.clone());
            let (base, synced) = (base.clone(), synced.clone());
            move |e: CompositionEvent| {
                composing.set(false);
                services.queue_input(InputEvent::Ime(Ime::End));
                let mut synced = synced.borrow_mut();
                if synced.is_some() {
                    let (base, now) = (base.borrow(), read_field(&field));
                    let selected = base.start != base.end;
                    for event in field_edit(&base, &now.text).events(selected) {
                        services.queue_input(event);
                    }
                    *synced = Some(now);
                    return;
                }
                field.set_value("");
                if let Some(text) = e.data().filter(|t| !t.is_empty()) {
                    services.queue_input(InputEvent::Ime(Ime::Commit { text }));
                }
            }
        });
        listen(target, "beforeinput", false, {
            let (composing, services, synced) =
                (composing.clone(), services.clone(), synced.clone());
            move |e: web_sys::InputEvent| {
                if composing.get() || e.is_composing() {
                    return;
                }
                if synced.borrow().is_some() && field_keeps(&e.input_type()) {
                    return;
                }
                e.prevent_default();
                for event in before_input(&e.input_type(), e.data()) {
                    services.queue_input(event);
                }
            }
        });

        let field = textarea.clone();
        let is_active = active.clone();
        listen(canvas.as_ref(), "focus", false, move |_: Event| {
            if is_active.get() {
                let _ = field.focus();
            }
        });
        // Browsers report trackpad pinches as Ctrl + wheel; zoom instead of scrolling or zooming
        // the page. Capturing at the canvas runs before winit's wheel listener there.
        listen(canvas.as_ref(), "wheel", true, {
            let (services, canvas) = (services.clone(), canvas.clone());
            move |e: WheelEvent| {
                if !e.ctrl_key() {
                    return;
                }
                e.prevent_default();
                e.stop_immediate_propagation();
                let rect = canvas.get_bounding_client_rect();
                let scale = web_sys::window().map_or(1.0, |w| w.device_pixel_ratio());
                services.queue_input(InputEvent::MagnifyGesture {
                    x: ((e.client_x() as f64 - rect.left()) * scale) as f32,
                    y: ((e.client_y() as f64 - rect.top()) * scale) as f32,
                    factor: wheel_magnify(e.delta_y(), e.delta_mode()),
                });
            }
        });
        let document_target: &EventTarget = document.as_ref();
        listen(document_target, "paste", false, {
            let services = services.clone();
            move |e: web_sys::ClipboardEvent| {
                if let Some(data) = e.clipboard_data() {
                    services.cache_clipboard(data.get_data("text/plain").unwrap_or_default());
                    cache_pasted_image(&services, &data);
                }
            }
        });
        // Safari lets a page write the clipboard only inside these events.
        for kind in ["copy", "cut"] {
            listen(document_target, kind, false, {
                let services = services.clone();
                move |e: web_sys::ClipboardEvent| {
                    let Some(text) = services.copy_text().filter(|t| !t.is_empty()) else {
                        return;
                    };
                    if let Some(data) = e.clipboard_data()
                        && data.set_data("text/plain", &text).is_ok()
                    {
                        e.prevent_default();
                        services.copied_in_event(text);
                    }
                }
            });
        }
        listen(document_target, "dragover", false, |e: DragEvent| {
            e.prevent_default()
        });
        listen(document_target, "drop", false, {
            let services = services.clone();
            move |e: DragEvent| {
                e.prevent_default();
                let Some(list) = e.data_transfer().and_then(|d| d.files()) else {
                    return;
                };
                let files: Vec<File> = (0..list.length()).filter_map(|i| list.get(i)).collect();
                let services = services.clone();
                spawn_local(async move {
                    let mut dropped = Vec::new();
                    for file in files {
                        match JsFuture::from(file.array_buffer()).await {
                            Ok(bytes) => {
                                let bytes = js_sys::Uint8Array::new(&bytes).to_vec();
                                dropped.push((file.name(), bytes));
                            }
                            Err(e) => log::warn!("dropped file {} unreadable: {e:?}", file.name()),
                        }
                    }
                    if !dropped.is_empty() {
                        services.drop_files(dropped);
                    }
                });
            }
        });
        // winit cancels key presses on the canvas, which would also cancel copy and paste.
        listen(document_target, "keydown", true, {
            let window = window.clone();
            move |e: KeyboardEvent| {
                window.set_prevent_default(!is_clipboard_shortcut(
                    &e.key(),
                    e.ctrl_key(),
                    e.meta_key(),
                ))
            }
        });
        let page = web_sys::window()?;
        listen(page.as_ref(), "focus", false, move |_: Event| {
            refresh_clipboard(services.clone(), false)
        });

        Some(Self {
            textarea,
            canvas,
            active,
            composing,
            synced,
        })
    }

    /// Focuses the field while text is wanted, places it at the caret, picks the keyboard and
    /// fills in the surrounding text.
    pub(crate) fn apply(&self, snapshot: &Snapshot) {
        let active = snapshot.ime.is_some() || snapshot.keyboard.is_some();
        self.active.set(active);
        let mode = snapshot.keyboard.map_or("none", TextPurpose::input_mode);
        let enter = match snapshot.keyboard {
            Some(TextPurpose::Multiline) => "enter",
            _ => "done",
        };
        let _ = self.textarea.set_attribute("inputmode", mode);
        let _ = self.textarea.set_attribute("enterkeyhint", enter);
        if let Some(ime) = snapshot.ime {
            let rect = self.canvas.get_bounding_client_rect();
            let scale = web_sys::window().map_or(1.0, |w| w.device_pixel_ratio());
            let style = self.textarea.style();
            let x = rect.left() + ime.area.x as f64 / scale;
            let y = rect.top() + ime.area.y as f64 / scale;
            let _ = style.set_property("left", &format!("{x}px"));
            let _ = style.set_property("top", &format!("{y}px"));
            let _ = style.set_property(
                "height",
                &format!("{}px", (ime.area.height as f64 / scale).max(1.0)),
            );
        }
        // Rewriting the field mid-composition would cancel it; the next change catches up.
        if !self.composing.get() {
            let wanted = snapshot.surrounding.as_ref().map(|s| {
                let (start, end) = s.selection();
                Field {
                    text: s.text.clone(),
                    start,
                    end,
                }
            });
            let mut synced = self.synced.borrow_mut();
            if *synced != wanted {
                match (&wanted, &snapshot.surrounding) {
                    (Some(f), Some(s)) => {
                        self.textarea.set_value(&f.text);
                        let (start, end) = (
                            byte_to_utf16(&f.text, f.start),
                            byte_to_utf16(&f.text, f.end),
                        );
                        let direction = if s.anchor > s.cursor {
                            "backward"
                        } else {
                            "forward"
                        };
                        let _ = self.textarea.set_selection_range_with_direction(
                            start as u32,
                            end as u32,
                            direction,
                        );
                    }
                    _ => self.textarea.set_value(""),
                }
                *synced = wanted;
            }
        }
        let focused = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.active_element())
            .is_some_and(|e| e.is_same_node(Some(self.textarea.as_ref())));
        if active && !focused {
            let _ = self.textarea.focus();
        } else if !active && focused {
            let _ = self.textarea.blur();
            let _ = self.canvas.unchecked_ref::<HtmlElement>().focus();
        }
    }
}

/// Re-dispatches a key event on the canvas, where winit listens.
fn forward(canvas: &HtmlCanvasElement, e: &KeyboardEvent) {
    let init = KeyboardEventInit::new();
    init.set_key(&e.key());
    init.set_code(&e.code());
    init.set_location(e.location());
    init.set_repeat(e.repeat());
    init.set_ctrl_key(e.ctrl_key());
    init.set_shift_key(e.shift_key());
    init.set_alt_key(e.alt_key());
    init.set_meta_key(e.meta_key());
    init.set_bubbles(true);
    init.set_cancelable(true);
    if let Ok(copy) = KeyboardEvent::new_with_keyboard_event_init_dict(&e.type_(), &init) {
        let _ = canvas.dispatch_event(&copy);
    }
}
