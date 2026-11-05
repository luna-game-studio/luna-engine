#[test]
fn logging_can_be_initialized_more_than_once_and_then_accepts_info_messages() {
    luna_platform::init_logging();
    luna_platform::init_logging();
    assert!(luna_platform::log::log_enabled!(
        luna_platform::log::Level::Info
    ));
    luna_platform::log::info!("logging works");
}
