fn main() -> std::process::ExitCode {
    match luna_demo::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("luna-demo: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
