/// Installs the platform logger (`RUST_LOG`-filtered stderr natively, the browser console on
/// the web) at `info` by default. Later calls do nothing.
pub fn init_logging() {
    #[cfg(not(target_arch = "wasm32"))]
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .try_init();

    #[cfg(target_arch = "wasm32")]
    {
        console_error_panic_hook::set_once();
        let _ = console_log::init_with_level(log::Level::Info);
    }
}
