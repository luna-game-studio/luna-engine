fn generate(js: &str) -> String {
    let world = bench::build(bench::Scenario::Frame, 16);
    bench::with_world(&world, || bc2rs::generate(&rt_quickjs::Qjs::new(js)))
}

#[test]
fn every_bench_system_translates() {
    let code = generate(&tsjs::bench_js());
    assert!(
        code.contains("// 11 of 11 systems translated."),
        "{}",
        &code[..400]
    );
}

#[test]
fn a_call_of_a_script_function_keeps_the_system_interpreted() {
    let js = tsjs::bench_js();
    assert!(js.contains("c.setT(i, t);"));
    let js =
        js.replace("c.setT(i, t);", "c.setT(i, keep(t));") + "\nfunction keep(x) { return x; }\n";
    let code = generate(&js);
    assert!(
        code.contains("// bench.cooldown: not translated: captured variable"),
        "{code}"
    );
    assert!(code.contains("// 10 of 11 systems translated."));
}

#[test]
fn try_catch_keeps_the_system_interpreted() {
    let js = tsjs::bench_js();
    let js = js.replace("c.setT(i, t);", "try { c.setT(i, t); } catch (e) { }");
    let code = generate(&js);
    assert!(
        code.contains("// bench.cooldown: not translated: opcode `catch`"),
        "{code}"
    );
}

#[test]
fn a_string_keeps_the_system_interpreted() {
    let js = tsjs::bench_js();
    let js = js.replace("c.setT(i, t);", "c.setT(i, t + \"\");");
    let code = generate(&js);
    assert!(
        code.contains("// bench.cooldown: not translated:"),
        "{code}"
    );
}
