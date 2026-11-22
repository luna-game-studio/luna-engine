#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `fps-and-replay asset <command>` is the asset tool with the demo's modules, `fps-and-replay module
    // <command>` the module tool.
    match args.first().map(String::as_str) {
        Some("asset") => return fps_and_replay::asset_tool(&args[1..]),
        Some("module") => return fps_and_replay::module_tool(&args[1..]),
        _ => {}
    }
    let run = match args.first().map(String::as_str) {
        Some("--editor") => fps_and_replay::run_editor,
        Some("--smoke-fixture") => fps_and_replay::run_fixture,
        _ => fps_and_replay::run,
    };
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fps-and-replay: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

// The web build is the library, started by the page with its pack; the binary is native only.
#[cfg(target_arch = "wasm32")]
fn main() {}
