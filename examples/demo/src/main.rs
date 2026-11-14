#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `luna-demo asset <command>` is the asset tool with the demo's modules.
    if args.first().map(String::as_str) == Some("asset") {
        return luna_demo::asset_tool(&args[1..]);
    }
    match luna_demo::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("luna-demo: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

// The web build is the library, started by the page with its pack; the binary is native only.
#[cfg(target_arch = "wasm32")]
fn main() {}
