use std::path::Path;
use std::process::Command;

/// Builds a program against the generated header and the cdylib next to this test binary.
pub fn compile(source: &str, executable: &str) -> Option<Command> {
    if Command::new("cc").arg("--version").output().is_err() {
        eprintln!("skipping: no C compiler (`cc`) found");
        return None;
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib_dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let exe = Path::new(env!("CARGO_TARGET_TMPDIR")).join(executable);
    let built = Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-o"])
        .arg(&exe)
        .arg(dir.join(source))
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
    let mut run = Command::new(exe);
    // Cargo's path also lists target/<profile>, which can hold an older copy of the library.
    run.env("LD_LIBRARY_PATH", &lib_dir);
    Some(run)
}
