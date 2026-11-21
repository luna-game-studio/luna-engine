//! `luna-asset`: checks, imports and packs the assets of a project that uses only engine
//! modules, and writes the schemas of its files. A game whose project lists modules of its own
//! runs the same tool from its binary (`luna::asset_tool` with its modules).

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    luna::asset_tool(&args, std::path::Path::new("luna.project"), &[])
}

// The browser has no project files to work on.
#[cfg(target_arch = "wasm32")]
fn main() {}
