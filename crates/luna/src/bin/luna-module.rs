//! `luna-module`: builds the compiled script modules of a project that uses only engine
//! modules. A game whose project lists modules of its own runs the same tool from its binary
//! (`luna::module_tool` with its modules).

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    luna::module_tool(&args, std::path::Path::new("project.luna"), &[])
}

// The browser has no project files to work on.
#[cfg(target_arch = "wasm32")]
fn main() {}
