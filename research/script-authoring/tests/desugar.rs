//! The desugaring: its output for the measured system, the compile errors it gives, and the
//! rewritten example modules running their own tests on every built backend.

use luna_app::App;
use luna_script::ScriptHost;
use luna_script::testing::run_script_tests;
use script_authoring::desugar;

const HEAD: &str = "import { module, f32 } from \"luna\";\nconst m = module(\"t.x\");\n\
                    const P = m.component(\"P\", { x: f32, y: f32 });\n\
                    const V = m.component(\"V\", { x: f32, y: f32 });\n";

fn errors(body: &str) -> Vec<String> {
    let src = format!("{HEAD}{body}");
    match desugar(&src) {
        Ok(out) => panic!("desugared without an error:\n{out}"),
        Err(e) => e.iter().map(|e| e.message.clone()).collect(),
    }
}

#[test]
fn each_becomes_the_chunk_loop_written_today() {
    let src = format!(
        "{HEAD}m.system(\"move\").write(P).read(V).each((p, v, it) => {{ p.x += v.x * it.dt; }});"
    );
    let out = desugar(&src).unwrap();
    for part in [
        "import { f32, component as $component",
        "const P = $component(\"t.x::P\"",
        "$system({ name: \"t.x.move\", query: { read: [V], write: [P] }, run($chunk) {",
        "const p = $chunk.write(P), v = $chunk.read(V);",
        "for (let $i = 0; $i < $chunk.len; $i++) {",
        "p.setX($i, p.x($i) + (v.x($i) * $chunk.dt));",
    ] {
        assert!(out.contains(part), "no `{part}` in:\n{out}");
    }
}

#[test]
fn a_return_ends_the_row_and_sends_and_gets_join_the_declaration() {
    let src = format!(
        "{HEAD}const C = m.channel(\"C\", {{ v: f32 }});\n\
         m.system(\"s\").read(P).each((p, it) => {{\n\
           for (let k = 0; k < 2; k++) {{ if (k) return; }}\n\
           const o = it.get(it.entity, V);\n\
           it.send(C, {{ v: p.x + (o ? o.x : 0) }});\n\
         }});"
    );
    let out = desugar(&src).unwrap();
    for part in [
        "reads: [V], sends: [C]",
        "$row: for (let $i = 0;",
        "if (k) continue $row;",
        "$chunk.get($chunk.entity($i), V)",
        "$chunk.send(C, { v: p.x($i) + (o ? o.x : 0) })",
    ] {
        assert!(out.contains(part), "no `{part}` in:\n{out}");
    }
}

#[test]
fn what_cannot_become_a_column_loop_is_a_compile_error() {
    let cases = [
        (
            "m.system(\"s\").read(P).each((p) => { p.x = 1; });",
            "is a read term",
        ),
        (
            "m.system(\"s\").write(P).each((p) => { p.z = 1; });",
            "has no field `z`",
        ),
        (
            "m.system(\"s\").write(P).each((p) => { keep(p); });",
            "is a row, not a value",
        ),
        (
            "m.system(\"s\").write(P).each((p) => { const y = (p.x = 1); });",
            "as a statement",
        ),
        (
            "m.system(\"s\").write(P).each((p) => { return 1; });",
            "returns nothing",
        ),
        (
            "m.system(\"s\").write(P).each(async (p) => {});",
            "no async",
        ),
        ("m.system(\"s\").write(P).each(step);", "written in place"),
        (
            "m.system(\"s\").write(P).each((p, it, more) => {});",
            "one parameter per term",
        ),
        (
            "m.system(\"s\").write(P).each((p, it) => { it.later; });",
            "has no `later`",
        ),
        ("m.system(\"s\").write(P);", "ends with .each"),
    ];
    for (body, want) in cases {
        let got = errors(body);
        assert!(
            got.iter().any(|e| e.contains(want)),
            "{body}: {got:?}, expected `{want}`"
        );
    }
}

#[test]
fn an_error_names_its_line_and_column() {
    let src = format!("{HEAD}m.system(\"s\").read(P).each((p) => {{\n  p.y = 1;\n}});");
    let e = desugar(&src).unwrap_err();
    assert_eq!((e[0].line, e[0].column), (6, 3), "{e:?}");
}

fn host() -> App {
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    app
}

/// Runs the tests of today's module `dir` against the sketch rewrite `examples/<stem>.ts`.
fn passes(make: fn() -> App, manifest: &str, stem: &str, rewrite: &str, tests: &str) {
    let code = desugar(rewrite).unwrap_or_else(|e| panic!("{stem}: {e:?}"));
    let entry = format!("{stem}.ts");
    let test = format!("{stem}.test.ts");
    let name = manifest
        .lines()
        .find_map(|l| l.strip_prefix("[module ")?.strip_suffix(']'))
        .unwrap()
        .to_string();
    let make_app = || {
        let mut app = make();
        luna_script::load_files(
            &mut app,
            manifest,
            &entry,
            [(entry.as_str(), code.as_str())],
        )
        .unwrap_or_else(|e| panic!("{stem}: {e}\n{code}"));
        app
    };
    let files = [(entry.as_str(), code.as_str()), (test.as_str(), tests)];
    let ran = run_script_tests(make_app, &name, files).unwrap_or_else(|e| panic!("{e:?}\n{code}"));
    assert!(ran > 0, "{stem}: no tests ran");
}

#[test]
fn the_rewritten_counter_passes_todays_counter_tests() {
    passes(
        host,
        include_str!("../../../crates/luna-demo/assets/modules/counter/counter.luna"),
        "counter",
        include_str!("../examples/counter.ts"),
        include_str!("../../../crates/luna-demo/assets/modules/counter/counter.test.ts"),
    );
}

#[test]
fn the_rewritten_orbit_gives_todays_hash_on_every_backend() {
    passes(
        host,
        include_str!("../../../crates/luna-script/examples/orbit/orbit.luna"),
        "orbit",
        include_str!("../examples/orbit.ts"),
        include_str!("../../../crates/luna-script/examples/orbit/orbit.test.ts"),
    );
}

#[test]
fn the_rewritten_spin_passes_todays_spin_tests() {
    fn scene() -> App {
        let mut app = host();
        app.add_module(luna_scene::SceneModule).unwrap();
        app
    }
    passes(
        scene,
        include_str!("../../../crates/luna-script/examples/guide/spin.luna"),
        "spin",
        include_str!("../examples/spin.ts"),
        include_str!("../../../crates/luna-script/examples/guide/spin.test.ts"),
    );
}
