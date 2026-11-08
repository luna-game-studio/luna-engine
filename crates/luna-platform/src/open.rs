//! Opening URIs with the system's handler.

/// Hands `uri` to the desktop's opener without waiting for it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_uri(uri: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};

    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = Command::new("xdg-open");
    let mut child = command
        .arg(uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not open {uri}: {e}"))?;
    // Reaps the opener so it does not linger as a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Opens `uri` in a new tab; browsers allow it shortly after a click or key press.
#[cfg(target_arch = "wasm32")]
pub(crate) fn open_uri(uri: &str) -> Result<(), String> {
    let window = web_sys::window().ok_or("no browser window")?;
    window
        .open_with_url_and_target_and_features(uri, "_blank", "noopener")
        .map(drop)
        .map_err(|e| format!("could not open {uri}: {e:?}"))
}
