#[path = "support/c_program.rs"]
mod c_program;

#[test]
fn a_c_program_drives_the_engine_through_the_header_and_library() {
    let Some(mut program) = c_program::compile("tests/c/smoke.c", "luna_smoke") else {
        return;
    };
    let run = program.output().unwrap();
    assert!(
        run.status.success(),
        "smoke failed ({}):\n{}{}",
        run.status,
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
