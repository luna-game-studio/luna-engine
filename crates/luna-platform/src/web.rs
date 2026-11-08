//! Browser backends: clipboard access and the hidden text field that receives IME composition,
//! mobile keyboard input and paste events (winit's web backend has none of these).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    CompositionEvent, Event, EventTarget, HtmlCanvasElement, HtmlElement, HtmlTextAreaElement,
    KeyboardEvent, KeyboardEventInit,
};
use winit::platform::web::WindowExtWebSys;
use winit::window::Window;

use crate::services::Snapshot;
use crate::web_text::{KeyDown, before_input, is_clipboard_shortcut, key_down, utf16_to_byte};
use crate::{Ime, InputEvent, Services, TextPurpose};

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

/// Reads the system clipboard into the cache in the background. Without `ask`, it reads only
/// if the page already has permission, so no prompt appears.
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
        match JsFuture::from(navigator.clipboard().read_text()).await {
            Ok(text) => services.cache_clipboard(text.as_string().unwrap_or_default()),
            Err(e) => log::warn!("clipboard read refused: {e:?}"),
        }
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

/// A hidden `<textarea>` that has focus while a text field wants text. It turns composition,
/// `beforeinput` and paste events into input events, and hands ordinary key presses to the
/// canvas so winit reports them as usual.
pub(crate) struct TextBridge {
    textarea: HtmlTextAreaElement,
    canvas: HtmlCanvasElement,
    active: Rc<Cell<bool>>,
}

impl TextBridge {
    pub(crate) fn new(window: Arc<Window>, services: Services) -> Option<Self> {
        let canvas = window.canvas()?;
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
            move |_: CompositionEvent| {
                composing.set(true);
                services.queue_input(InputEvent::Ime(Ime::Start));
            }
        });
        // During a composition the field holds exactly the composition text.
        listen(target, "input", false, {
            let (composing, services, field) =
                (composing.clone(), services.clone(), textarea.clone());
            move |_: web_sys::InputEvent| {
                if !composing.get() {
                    field.set_value("");
                    return;
                }
                let text = field.value();
                let at = |o: Result<Option<u32>, _>| {
                    utf16_to_byte(&text, o.ok().flatten().unwrap_or(u32::MAX) as usize)
                };
                let cursor = Some((at(field.selection_start()), at(field.selection_end())));
                services.queue_input(InputEvent::Ime(Ime::Preedit { text, cursor }));
            }
        });
        listen(target, "compositionend", false, {
            let (composing, services, field) =
                (composing.clone(), services.clone(), textarea.clone());
            move |e: CompositionEvent| {
                composing.set(false);
                field.set_value("");
                services.queue_input(InputEvent::Ime(Ime::End));
                if let Some(text) = e.data().filter(|t| !t.is_empty()) {
                    services.queue_input(InputEvent::Ime(Ime::Commit { text }));
                }
            }
        });
        listen(target, "beforeinput", false, {
            let (composing, services) = (composing.clone(), services.clone());
            move |e: web_sys::InputEvent| {
                if composing.get() || e.is_composing() {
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
        let document_target: &EventTarget = document.as_ref();
        listen(document_target, "paste", false, {
            let services = services.clone();
            move |e: web_sys::ClipboardEvent| {
                if let Some(text) = e
                    .clipboard_data()
                    .and_then(|d| d.get_data("text/plain").ok())
                {
                    services.cache_clipboard(text);
                }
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
        })
    }

    /// Focuses the field while text is wanted, places it at the caret and picks the keyboard.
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
