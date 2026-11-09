//! Prints `{"engine": "v8-native" | "v8-jitless-native", "bits": ...}` with
//! `scripts/mathbits.js`'s result. `V8_JITLESS=1` runs V8 with `--jitless`.

const MATHBITS: &str = include_str!("../../../../scripts/mathbits.js");

fn main() {
    let jitless = std::env::var("V8_JITLESS").as_deref() == Ok("1");
    if jitless {
        v8::V8::set_flags_from_string("--jitless");
    }
    let platform = v8::new_default_platform(0, false).make_shared();
    v8::V8::initialize_platform(platform);
    v8::V8::initialize();
    let mut isolate = v8::Isolate::new(v8::CreateParams::default());
    let bits = {
        v8::scope!(let hs, &mut isolate);
        let context = v8::Context::new(hs, Default::default());
        let scope = &mut v8::ContextScope::new(hs, context);
        let src = format!("{MATHBITS}\nmathbits()");
        let code = v8::String::new(scope, &src).unwrap();
        let v = v8::Script::compile(scope, code, None)
            .unwrap()
            .run(scope)
            .unwrap();
        v.to_rust_string_lossy(scope)
    };
    let engine = if jitless {
        "v8-jitless-native"
    } else {
        "v8-native"
    };
    println!("{{\"engine\":\"{engine}\",\"bits\":{bits}}}");
}
