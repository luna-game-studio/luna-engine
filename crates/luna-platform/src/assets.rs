use std::fmt;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetError {
    /// The path is empty, absolute, uses `\` or leaves the asset root.
    InvalidPath(String),
    NotFound(String),
    Io(String),
    /// Non-success HTTP status from a web fetch (404 is reported as `NotFound`).
    Http(u16),
}

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssetError::InvalidPath(p) => write!(
                f,
                "asset path `{p}` is not a relative path inside the asset root"
            ),
            AssetError::NotFound(p) => write!(f, "asset `{p}` not found"),
            AssetError::Io(e) => write!(f, "asset read failed: {e}"),
            AssetError::Http(s) => write!(f, "asset fetch failed with HTTP status {s}"),
        }
    }
}

impl std::error::Error for AssetError {}

/// Reads game data relative to an asset root: a directory natively, a URL prefix on the web.
#[derive(Debug, Clone)]
pub struct Assets {
    root: String,
}

impl Default for Assets {
    fn default() -> Self {
        Self::new("assets")
    }
}

impl Assets {
    pub fn new(root: impl Into<String>) -> Self {
        Self { root: root.into() }
    }

    /// Joins a `/`-separated relative asset path onto the root.
    pub fn resolve(&self, path: &str) -> Result<String, AssetError> {
        let invalid = || AssetError::InvalidPath(path.to_owned());
        // `:` covers drive letters and URL schemes; `\` is a separator on Windows only.
        if path.starts_with('/') || path.contains(['\\', ':']) {
            return Err(invalid());
        }
        let mut segments = Vec::new();
        for segment in path.split('/') {
            match segment {
                "" | "." => {}
                ".." => return Err(invalid()),
                s => segments.push(s),
            }
        }
        if segments.is_empty() {
            return Err(invalid());
        }
        let root = self.root.trim_end_matches('/');
        let rel = segments.join("/");
        Ok(if root.is_empty() {
            rel
        } else {
            format!("{root}/{rel}")
        })
    }

    /// Starts reading a whole asset. Poll the request once per frame until it yields.
    pub fn read_bytes(&self, path: &str) -> AssetRequest {
        let request = AssetRequest::default();
        match self.resolve(path) {
            Err(e) => request.complete(Err(e)),
            Ok(location) => start_read(location, request.clone()),
        }
        request
    }
}

pub type AssetResult = Result<Vec<u8>, AssetError>;

/// Handle to an asset read that may finish later (web) or has already finished (native).
#[derive(Debug, Clone, Default)]
pub struct AssetRequest(Arc<Mutex<Option<AssetResult>>>);

impl AssetRequest {
    /// Takes the result once it is ready; `None` while pending and after it was taken.
    pub fn poll(&self) -> Option<AssetResult> {
        self.0.lock().unwrap().take()
    }

    fn complete(&self, result: AssetResult) {
        *self.0.lock().unwrap() = Some(result);
    }
}

// shortcut: native reads block the caller; move to a worker thread once large assets stream in.
#[cfg(not(target_arch = "wasm32"))]
fn start_read(location: String, request: AssetRequest) {
    request.complete(std::fs::read(&location).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AssetError::NotFound(location),
        _ => AssetError::Io(format!("{location}: {e}")),
    }));
}

#[cfg(target_arch = "wasm32")]
fn start_read(location: String, request: AssetRequest) {
    wasm_bindgen_futures::spawn_local(async move { request.complete(fetch(location).await) });
}

#[cfg(target_arch = "wasm32")]
async fn fetch(url: String) -> AssetResult {
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;

    let js_err = |e: JsValue| AssetError::Io(format!("{url}: {e:?}"));
    let window = web_sys::window().ok_or_else(|| AssetError::Io("no browser window".into()))?;
    let response: web_sys::Response = JsFuture::from(window.fetch_with_str(&url))
        .await
        .map_err(js_err)?
        .dyn_into()
        .map_err(js_err)?;
    match response.status() {
        200..=299 => {}
        404 => return Err(AssetError::NotFound(url)),
        status => return Err(AssetError::Http(status)),
    }
    let buffer = JsFuture::from(response.array_buffer().map_err(js_err)?)
        .await
        .map_err(js_err)?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}
