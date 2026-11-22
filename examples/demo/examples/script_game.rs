//! Runs one of the native script game projects.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::{path::Path, process::ExitCode};

    let mut args = std::env::args().skip(1);
    let game = args.next();
    let (Some(game @ ("orchard" | "rainroot" | "canal")), None) = (game.as_deref(), args.next())
    else {
        eprintln!("Usage: script_game <orchard|rainroot|canal>");
        return ExitCode::FAILURE;
    };
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("games")
        .join(game)
        .join("luna.project");
    match luna::run_project(project, &[]) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{game}: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
