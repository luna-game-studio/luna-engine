//! Scripts print what their `.out` files say.

use std::fs;
use std::path::Path;

use luna_js::testing::Host;

/// Runs a script and returns what it printed, with a last line for an exception nothing
/// caught.
fn run(path: &Path) -> String {
    let source = fs::read_to_string(path).unwrap();
    let mut host = Host::new();
    let name = path.file_name().unwrap().to_string_lossy();
    let outcome = host.run(&name, &source);
    let mut output = host.take_output();
    if let Err(exception) = outcome {
        let at = exception
            .at
            .as_ref()
            .map_or(String::new(), |at| format!(" at {}:{}", at.line, at.column));
        output.push_str(&format!("Uncaught {}{at}\n", host.describe(&exception)));
    }
    output
}

#[test]
fn every_script_prints_what_its_out_file_says() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts");
    let mut scripts: Vec<_> = fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    scripts.retain(|path| path.extension().is_some_and(|extension| extension == "js"));
    // `LUNA_JS_SCRIPTS=closures,this` runs those alone: what a slow checker has time for.
    if let Ok(only) = std::env::var("LUNA_JS_SCRIPTS") {
        let named = |path: &std::path::PathBuf| {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            only.split(',').any(|name| name == stem)
        };
        scripts.retain(named);
    }
    scripts.sort();
    assert!(!scripts.is_empty());
    let mut wrong = Vec::new();
    for script in scripts {
        let printed = run(&script);
        let expected = fs::read_to_string(script.with_extension("out")).unwrap_or_default();
        if printed != expected {
            // The lines that differ, the first few of them.
            let lines = printed.lines().zip(expected.lines()).enumerate();
            let differing = lines
                .filter(|(_, (printed, expected))| printed != expected)
                .take(5);
            let shown: Vec<String> = differing
                .map(|(line, (printed, expected))| {
                    format!(
                        "  line {}: printed {printed:?}, expected {expected:?}",
                        line + 1
                    )
                })
                .collect();
            let counts = format!(
                "{} lines printed, {} expected",
                printed.lines().count(),
                expected.lines().count()
            );
            wrong.push(format!(
                "{}: {counts}\n{}",
                script.display(),
                shown.join("\n")
            ));
            if std::env::var_os("LUNA_JS_PRINTED").is_some() {
                fs::write(script.with_extension("printed"), &printed).unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
