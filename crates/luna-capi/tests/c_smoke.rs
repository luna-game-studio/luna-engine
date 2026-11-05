use std::path::Path;
use std::process::Command;

/// Compiles `tests/c/smoke.c` against the generated header and the cdylib, then runs it.
#[test]
fn a_c_program_drives_the_engine_through_the_header_and_library() {
    if Command::new("cc").arg("--version").output().is_err() {
        eprintln!("skipping: no C compiler (`cc`) found");
        return;
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    // Integration tests run from target/<profile>/deps, next to the cdylib cargo built.
    let lib_dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let exe = Path::new(env!("CARGO_TARGET_TMPDIR")).join("luna_smoke");
    let built = Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-o"])
        .arg(&exe)
        .arg(dir.join("tests/c/smoke.c"))
        .arg("-I")
        .arg(dir.join("include"))
        .arg("-L")
        .arg(&lib_dir)
        .arg(format!("-Wl,-rpath,{}", lib_dir.display()))
        .arg("-lluna_capi")
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "cc failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    // Cargo's library path also lists target/<profile>, which may hold an older copy of the cdylib.
    let run = Command::new(&exe)
        .env("LD_LIBRARY_PATH", &lib_dir)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "smoke failed ({}):\n{}{}",
        run.status,
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
