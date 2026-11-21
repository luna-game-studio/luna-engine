use std::sync::Once;

pub struct Js(v8::OwnedIsolate);

impl Js {
    pub fn new() -> Self {
        static START: Once = Once::new();
        START.call_once(|| {
            v8::V8::initialize_platform(
                v8::new_unprotected_default_platform(0, false).make_shared(),
            );
            v8::V8::initialize();
        });
        Self(v8::Isolate::new(Default::default()))
    }

    pub fn eval(&mut self, code: &str) -> String {
        v8::scope!(let scope, &mut self.0);
        let context = v8::Context::new(scope, Default::default());
        let scope = &mut v8::ContextScope::new(scope, context);
        v8::tc_scope!(let scope, scope);
        let source = v8::String::new(scope, code).expect("a JavaScript source string");
        let result = v8::Script::compile(scope, source, None).and_then(|s| s.run(scope));
        match result {
            Some(result) => result.to_rust_string_lossy(scope),
            None => {
                let exception = scope.exception().expect("a JavaScript exception");
                panic!("{}", exception.to_rust_string_lossy(scope));
            }
        }
    }
}
