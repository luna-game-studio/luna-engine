//! `eval`, direct and indirect, the `with` statement, and the constructors that make
//! functions from text.

use luna_js::bytecode::{Code, Constant, disassemble};
use luna_js::front::Goal;
use luna_js::heap::Ref;
use luna_js::testing::Host;

/// Runs `source` as a script and gives what it printed.
fn run(source: &str) -> String {
    let mut host = Host::new();
    if let Err(thrown) = host.run("eval.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn direct_eval_declares_vars_in_the_callers_function_in_sloppy_mode() {
    let printed = run("var x = 'global';
         function f() {
             eval('var x = \"local\"; var y = 1; function g() { return 2; }');
             print(x, y, g(), delete y, typeof y);
         }
         f();
         print(x, typeof g);
         function shadow() { var x = 'own'; eval('var x = \"changed\"'); return x; }
         print(shadow());");
    assert_eq!(
        printed,
        "local 1 2 true undefined\nglobal undefined\nchanged\n"
    );
}

#[test]
fn direct_eval_in_strict_code_keeps_its_declarations_in_its_own_scope() {
    let printed = run("'use strict';
         var x = 'global';
         function f() { eval('var x = 1; var y = 2;'); return [x, typeof y]; }
         print(f());
         print(eval('var z = 3; z'), typeof z);
         function g() { eval('\"use strict\"; var w = 1'); return typeof w; }
         print(g());");
    assert_eq!(printed, "global,undefined\n3 undefined\nundefined\n");
}

#[test]
fn a_direct_eval_whose_var_conflicts_with_a_lexical_binding_throws_a_syntax_error_before_running() {
    let printed = run("var ran = false;
         function f() {
             let x = 1;
             { try { eval('ran = true; var x;'); } catch (e) { print(e.constructor.name, ran); } }
         }
         f();
         let top = 1;
         try { eval('ran = true; var top;'); } catch (e) { print(e.constructor.name, ran); }
         try { (0, eval)('ran = true; function top() {}'); } catch (e) { print(e.constructor.name, ran); }
         function caught() { try { throw 0; } catch (e) { eval('var e = 2'); return e; } }
         print(caught());");
    assert_eq!(
        printed,
        "SyntaxError false\nSyntaxError false\nSyntaxError false\n2\n"
    );
}

#[test]
fn indirect_eval_runs_in_the_global_scope_of_its_realm() {
    let printed = run("var x = 'global';
         function f() {
             var x = 'local';
             var indirect = eval;
             return [indirect('x'), (0, eval)('var made = 1; this === globalThis')];
         }
         print(f(), made, Object.getOwnPropertyDescriptor(globalThis, 'made').configurable);
         print(eval('1; if (true) {}'), eval('2; {}'), eval('3; var v = 4;'), eval(5), eval());");
    assert_eq!(printed, "global,true 1 true\nundefined 2 3 5 undefined\n");
}

/// The code of the function called `name` among the constants of `code`, at any depth.
fn function(code: &Ref<Code>, name: &str) -> Option<Ref<Code>> {
    for constant in code.constants.iter() {
        if let Constant::Code(inner) = constant {
            let named = String::from_utf16_lossy(&inner.name.units().collect::<Vec<u16>>());
            if named == name {
                return Some(inner.clone());
            }
            if let Some(found) = function(inner, name) {
                return Some(found);
            }
        }
    }
    None
}

#[test]
fn a_function_containing_direct_eval_resolves_its_names_at_run_time_and_others_at_compile_time() {
    let mut host = Host::new();
    let source = "function outer() {
             var a = 1;
             function evaluating(s) { eval(s); return a + b; }
             function plain() { return a + b; }
             return [evaluating, plain];
         }";
    let code = host.rt.compile("names.js", source, Goal::Script).unwrap();
    let listing = |name: &str| disassemble(&host.rt, &function(&code, name).unwrap());
    let (evaluating, plain) = (listing("evaluating"), listing("plain"));
    // A name an eval may declare is looked for in the function's own variables first.
    assert!(evaluating.contains("ScopeFind"), "{evaluating}");
    assert!(evaluating.contains("CallEval"), "{evaluating}");
    assert!(!plain.contains("ScopeFind"), "{plain}");
    assert!(plain.contains("GetGlobal"), "{plain}");
}

#[test]
fn with_reads_and_writes_through_the_object_and_skips_unscopables() {
    let printed = run("var x = 'global', y = 'global y';
         var o = { x: 'object', y: 'object y', f: function () { return this === o; } };
         o[Symbol.unscopables] = { y: true };
         with (o) {
             print(x, y, f());
             x = 'assigned';
             var y = 'declared';
         }
         print(o.x, x, o.y, y);
         with ([]) { print(typeof keys, typeof push); }");
    assert_eq!(
        printed,
        "object global y true\nassigned global object y declared\nundefined function\n"
    );
}

#[test]
fn a_with_object_s_binding_changes_between_two_reads_of_the_same_name() {
    let printed = run("var x = 'global';
         var o = {};
         function read() { return x; }
         with (o) {
             var inner = function () { return x; };
             print(x, inner());
             o.x = 'object';
             print(x, inner(), read());
             delete o.x;
             print(x);
         }
         var p = { x: 1 };
         with (p) { x = (delete p.x, 2); }
         print(p.x, x);");
    assert_eq!(
        printed,
        "global global\nobject object global\nglobal\n2 global\n"
    );
}

#[test]
fn the_function_constructor_parses_parameters_and_body_separately_and_rejects_a_body_that_closes_the_parameters()
 {
    let printed = run("print(Function('a', 'b', 'return a + b')(1, 2));
         print(new Function('a, b', 'c', 'return a + b + c')(1, 2, 3));
         var errors = [];
         for (var args of [['a){ return 1; }; (function(', ''], ['/*', '*/){'],
                           ['', '}); (function() {'], ['a', 'b', '}']]) {
             try { Function.apply(null, args); errors.push('none'); }
             catch (e) { errors.push(e.constructor.name); }
         }
         print(errors);
         print(Function('return typeof anonymous')());");
    assert_eq!(
        printed,
        "3\n6\nSyntaxError,SyntaxError,SyntaxError,SyntaxError\nundefined\n"
    );
}

#[test]
fn a_dynamic_function_takes_its_prototype_from_new_target_s_realm() {
    let mut host = Host::new();
    host.install_262();
    let printed = host.run(
        "realms.js",
        "var other = $262.createRealm().global;
         var C = new other.Function();
         C.prototype = null;
         var f = Reflect.construct(Function, [], C);
         print(Object.getPrototypeOf(f) === other.Function.prototype);
         var GeneratorFunction = Object.getPrototypeOf(function* () {}).constructor;
         var g = Reflect.construct(GeneratorFunction, ['yield 1'], C);
         print(Object.getPrototypeOf(g) === Object.getPrototypeOf(other.eval('(function* () {})')));
         print(Object.getPrototypeOf(g.prototype) === GeneratorFunction.prototype.prototype);",
    );
    if let Err(thrown) = printed {
        panic!("{}", host.describe(&thrown));
    }
    assert_eq!(host.take_output(), "true\ntrue\ntrue\n");
}

#[test]
fn function_to_string_of_a_dynamic_function_is_the_synthesized_source() {
    let printed = run(
        "print(JSON.stringify(Function('a', 'b', 'return a').toString()));
         var AsyncFunction = (async function () {}).constructor;
         var AsyncGeneratorFunction = (async function* () {}).constructor;
         print(JSON.stringify(AsyncFunction('await 1').toString()));
         print(JSON.stringify(AsyncGeneratorFunction('x', '').toString()));
         print(Function().name, Function('').length);",
    );
    assert_eq!(
        printed,
        "\"function anonymous(a,b\\n) {\\nreturn a\\n}\"\n\
         \"async function anonymous(\\n) {\\nawait 1\\n}\"\n\
         \"async function* anonymous(x\\n) {\\n\\n}\"\n\
         anonymous 0\n"
    );
}

#[test]
fn eval_and_functions_from_text_are_refused_in_a_realm_that_does_not_compile_strings() {
    let mut host = Host::new();
    let realm = host.rt.realm();
    host.rt.set_compile_strings(&realm, false);
    let printed = host.run(
        "refused.js",
        "for (var make of [function () { return eval('1'); }, function () { return (0, eval)('1'); },
                           function () { return Function('return 1'); },
                           function () { return (function () {}).constructor('return 1'); },
                           function () { return (function* () {}).constructor('yield 1'); }]) {
             try { make(); print('made'); } catch (e) { print(e.constructor.name); }
         }",
    );
    if let Err(thrown) = printed {
        panic!("{}", host.describe(&thrown));
    }
    assert_eq!(
        host.take_output(),
        "EvalError\nEvalError\nEvalError\nEvalError\nEvalError\n"
    );
}

/// The fuel `work` takes after `setup`, what it owes included.
fn fuel_of(setup: &str, work: &str) -> u64 {
    let limits = luna_js::limits::Limits {
        fuel: luna_js::limits::Fuel::Units(1 << 40),
        ..Default::default()
    };
    let mut host = Host::with_limits(limits);
    host.run("setup.js", setup).unwrap();
    host.run("empty.js", "").unwrap();
    let before = host.rt.fuel_used();
    host.run("work.js", work).unwrap();
    host.run("empty.js", "").unwrap();
    host.rt.fuel_used() - before
}

#[test]
fn eval_and_the_function_constructors_cost_a_unit_a_byte_of_the_text_they_compile() {
    const BYTES: usize = 100_000;
    let setup = format!("var text = '{}', empty = '';", " ".repeat(BYTES));
    for (long, short) in [
        ("eval(text);", "eval(empty);"),
        ("(0, eval)(text);", "(0, eval)(empty);"),
        ("Function(text);", "Function(empty);"),
        (
            "(function* () {}).constructor(text);",
            "(function* () {}).constructor(empty);",
        ),
    ] {
        let compiled = fuel_of(&setup, long) - fuel_of(&setup, short);
        assert!(compiled >= BYTES as u64 - 100, "{long}: {compiled}");
    }
}

#[test]
fn each_direct_eval_costs_a_unit_as_a_call_does() {
    const CALLS: u64 = 10_000;
    let evals = fuel_of("", &format!("for (var i = 0; i < {CALLS}; i++) eval('');"));
    let none = fuel_of(
        "",
        &format!("for (var i = 0; i < {CALLS}; i++) i + '';    "),
    );
    assert!(evals - none >= CALLS - 100, "{}", evals - none);
}

/// A function's body that binds `names` variables a closure captures, then `body`.
fn many_names(names: usize, body: &str) -> String {
    let lets: Vec<String> = (0..names).map(|n| format!("a{n} = {n}")).collect();
    format!(
        "function outer() {{ let {}; function keep() {{ return [{}]; }} {body} }}",
        lets.join(", "),
        (0..names)
            .map(|n| format!("a{n}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// The accounted size that compiling `text` adds while its code is kept.
fn compiled_size(text: &str) -> u64 {
    let mut host = Host::new();
    host.rt.collect();
    let before = host.rt.heap.accounted();
    let code = host.rt.compile("size.js", text, Goal::Script).unwrap();
    host.rt.collect();
    let after = host.rt.heap.accounted();
    drop(code);
    after - before
}

#[test]
fn eval_calls_in_a_scope_with_many_names_share_one_list_of_them() {
    const NAMES: usize = 2000;
    let sites = |count: usize| many_names(NAMES, &"eval('');".repeat(count));
    let (one, many) = (compiled_size(&sites(1)), compiled_size(&sites(1001)));
    // A call's own instructions, decoded too, its constant and feedback: no list of the
    // 2,000 names of its own.
    let each = (many - one) / 1000;
    assert!(each < 512, "{each} bytes for each call");
}

#[test]
fn the_names_each_function_with_an_eval_sees_cost_a_unit_each_and_count_in_its_size() {
    const NAMES: usize = 1000;
    const FUNCTIONS: usize = 100;
    let functions = |callee: &str| {
        let made: String = (0..FUNCTIONS)
            .map(|n| format!("function f{n}() {{ {callee}(''); }}"))
            .collect();
        many_names(NAMES, &made)
    };
    let (evals, calls) = (functions("eval"), functions("evax"));
    let charged = fuel_of("", &evals) - fuel_of("", &calls);
    assert!(charged >= (NAMES * FUNCTIONS) as u64, "{charged}");
    let counted = compiled_size(&evals) - compiled_size(&calls);
    // 48 bytes a name in a scope, besides the instruction that captures it.
    assert!(counted >= 48 * (NAMES * FUNCTIONS) as u64, "{counted}");
}

#[test]
fn a_syntax_error_of_an_eval_shows_at_most_the_start_of_a_long_name() {
    let printed = run("var long = 'k'.repeat(100000);
         try { eval('let ' + long + ' = 1; let ' + long + ' = 2;'); } catch (e) {
             print(e.name, e.message.length < 400);
         }");
    assert_eq!(printed, "SyntaxError true\n");
}

#[test]
fn the_function_of_an_eval_counts_what_it_captures() {
    const NAMES: usize = 20_000;
    let lets: Vec<String> = (0..NAMES).map(|n| format!("a{n} = {n}")).collect();
    let names: Vec<String> = (0..NAMES).map(|n| format!("a{n}")).collect();
    // The eval's code reaches every binding, and its function is kept.
    let source = |text: &str| {
        format!(
            "function outer() {{ let {}; function keep() {{ return [{}]; }} return eval({text:?}); }}
             var kept = outer();",
            lets.join(", "),
            names.join(", ")
        )
    };
    let size = |text: &str| {
        let mut host = Host::new();
        host.run("eval.js", &source(text)).unwrap();
        host.rt.collect();
        host.rt.heap.accounted()
    };
    let reaching = format!("(function () {{ return [{}]; }})", names.join(", "));
    let none = format!(
        "(function () {{ return [{}]; }})",
        vec!["0"; NAMES].join(", ")
    );
    let (all, nothing) = (size(&reaching), size(&none));
    // Each binding a capture of the eval's function and of the function it made.
    assert!(
        all >= nothing + 16 * NAMES as u64,
        "{all} against {nothing}"
    );
}

#[test]
fn a_var_an_eval_declares_in_parameters_is_apart_from_the_bodys_var_of_the_name() {
    let printed = run("var x = 'outside', probe;
         var arrow = (a = eval('var x = \"param\"'), read = () => x) => {
             var x = 'body';
             probe = () => x;
             return read();
         };
         print(arrow(), probe(), x);
         function plain(a = eval('var x = \"param\"'), read = () => x) {
             var x = 'body';
             probe = () => x;
             return read();
         }
         print(plain(), probe(), x);
         var unshadowed = (a = eval('var y = \"param\"'), read = () => y) => {
             probe = () => y;
             return read();
         };
         print(unshadowed(), probe(), typeof y);
         var args = (a = eval('var arguments = \"param\"'), read = () => arguments) => {
             var arguments = 'body';
             return [arguments, read()];
         };
         print(args());");
    assert_eq!(
        printed,
        "param body outside\nparam body outside\nparam param undefined\nbody,param\n"
    );
}

#[test]
fn text_given_to_eval_keeps_each_lone_surrogate_of_its_literals() {
    let printed = run(r#"function units(s) {
             var r = [];
             for (var i = 0; i < s.length; i++) r.push(s.charCodeAt(i).toString(16));
             return r.join(' ');
         }
         for (var c of ['\uD800', '\uDC00']) {
             print(units(eval('"' + c + '0"')), units(eval("'\\" + c + "'")));
             print(units(eval('`' + c + '`')), units(eval('String.raw`\\' + c + '${1}' + c + '`')));
             print(units(eval('/\\' + c + '/').source), eval('/' + c + '/u').test(c));
             var text = 'function () { return "' + c + '"; }';
             print(eval('(' + text + ')').toString() === text, units(Function('return "' + c + '"')()));
             try { eval('var a' + c); } catch (e) { print(e.constructor.name); }
         }
         print(units(eval('String.raw`\\uD800`')), units(eval('"\\uD800' + '\uDC00' + '"')));"#);
    assert_eq!(
        printed,
        "d800,30 d800\nd800 5c,d800,31,d800\n5c,d800 true\ntrue d800\nSyntaxError\n\
         dc00,30 dc00\ndc00 5c,dc00,31,dc00\n5c,dc00 true\ntrue dc00\nSyntaxError\n\
         5c,75,44,38,30,30 d800,dc00\n"
            .replace(',', " ")
    );
}

#[test]
fn compiling_text_with_lone_surrogates_costs_a_unit_a_byte_of_its_text() {
    const UNITS: u64 = 100_000;
    let setup = format!("var text = '\"' + '\\uD800'.repeat({UNITS}) + '\"', empty = '\"\"';");
    for (long, short) in [
        ("eval(text);", "eval(empty);"),
        ("Function(text);", "Function(empty);"),
    ] {
        let compiled = fuel_of(&setup, long) - fuel_of(&setup, short);
        // A lone surrogate is three bytes of the text the parser reads.
        assert!(
            (3 * UNITS - 100..3 * UNITS + 100).contains(&compiled),
            "{long}: {compiled}"
        );
    }
}

#[test]
fn a_function_s_constructor_takes_room_for_its_text_only() {
    const UNITS: u64 = 100_000;
    // A body of letters, and of lone surrogates: a byte and three bytes of the text each.
    for (unit, bytes) in [("a", 1), ("\\uD800", 3)] {
        // Room for the text, which the code keeps, and a little more for the compile.
        for (room, fits) in [(bytes * UNITS + (64 << 10), true), (bytes * UNITS, false)] {
            let mut host = Host::new();
            let setup = format!("var text = '//' + '{unit}'.repeat({UNITS});");
            host.run("setup.js", &setup).unwrap();
            host.rt.collect();
            host.rt.heap.set_cap(Some(host.rt.heap.accounted() + room));
            match host.run("work.js", "Function(text);") {
                Ok(_) => assert!(fits, "{unit} compiled in {room} bytes"),
                Err(thrown) => {
                    assert!(!fits, "{unit} in {room} bytes: {}", host.describe(&thrown));
                    assert_eq!(thrown.terminated, Some(luna_js::limits::Terminated::Memory));
                }
            }
        }
    }
}

#[test]
fn an_eval_in_a_closure_of_the_parameters_sees_none_of_the_bodys_declarations() {
    let printed = run("var x = 'g';
         print((function (a = () => eval('x')) { var x = 1; return a(); })());
         print((function (a = () => eval('typeof h')) { function h() {} return a(); })());
         print((function (a = () => eval('typeof l')) { let l = 1; return a(); })());
         print(((a = () => eval('x')) => { var x = 1; return a(); })());");
    assert_eq!(printed, "g\nundefined\nundefined\ng\n");
}

#[test]
fn the_vars_of_an_eval_in_the_body_are_apart_from_those_of_an_eval_in_the_parameters() {
    let printed = run("var f = function (a = eval('var x = 1'), b = () => x) {
             eval('var x = 3');
             return [x, b()];
         };
         print(f());
         var g = (a = eval('var y = 1'), b = () => y) => { eval('var y = 3'); return [y, b()]; };
         print(g());
         var h = function (a = eval('var z = 1')) { eval('z = 2'); return z; };
         print(h());");
    assert_eq!(printed, "3,1\n3,1\n2\n");
}

#[test]
fn a_syntax_error_at_a_lone_surrogate_is_at_its_code_unit_and_names_an_unexpected_character() {
    let error = |source: &str| {
        let mut host = Host::new();
        let thrown = host.run("test.js", source).unwrap_err();
        let column = thrown.at.as_ref().expect("a position").column;
        (host.describe(&thrown), column)
    };
    for (source, column) in [
        ("eval('\\uD800')", 1),
        ("eval('\\uD800\\uD800 1')", 1),
        ("eval('1 + \\uDC00')", 5),
        ("Function('\\uD800\\uD800', '')", 20),
    ] {
        let (message, at) = error(source);
        assert!(
            message.contains("unexpected character"),
            "{source}: {message}"
        );
        assert_eq!(at, column, "{source}: {message}");
    }
    // A regular expression's error is where it is in the same pattern of other characters.
    let (message, at) = error("eval('/\\uD800\\uD800(/')");
    assert!(message.contains("invalid regular expression"), "{message}");
    assert_eq!(at, error("eval('/ab(/')").1, "{message}");
    let (message, at) = error("eval('/\\uD800\\uD800[b-a]/')");
    assert_eq!(at, error("eval('/ab[b-a]/')").1, "{message}");
}

#[test]
fn an_eval_in_the_body_declares_a_var_named_as_a_parameter_in_the_bodys_scope() {
    let printed = run("function kind(get) { try { return String(get()); } catch (e) { return e.constructor.name; } }
         print(kind(() => (function (a, b = 1) { eval('var a = 11'); return a; })(4)),
               kind(() => (function (a = 1) { eval('var a = 11'); return a; })(4)),
               kind(() => (function (a, b = 1) { eval('function a() {}'); return typeof a; })(4)));
         print(kind(() => ((a, b = 1) => { eval('var a = 11'); return a; })(4)),
               kind(() => ((a, b = 1) => { eval('function a() {}'); return typeof a; })(4)),
               kind(() => (function (a, b = 1) { { eval('var a = 11'); } return (() => a)(); })(4)));
         print(kind(() => (function (a, b = () => a) { eval('var a = 11'); return [a, b(), delete a, a]; })(4)));
         print(kind(() => (function (a, b = 1) { let c; eval('var c = 11'); return c; })(4)),
               kind(() => (function (a = eval('var a = 5')) { return a; })()));");
    assert_eq!(
        printed,
        "11 11 function\n11 function 11\n11,4,true,4\nSyntaxError SyntaxError\n"
    );
}

#[test]
fn a_var_arguments_an_eval_of_the_body_declares_is_what_the_body_reads_as_arguments() {
    let printed = run("print((function (b = 1) { eval('var arguments = 3'); return arguments; })());
         print((function (b) { eval('var arguments = 3'); return arguments; })());
         print((function (b = 1) { eval('var arguments = 3'); return eval('arguments'); })());
         print((function (b = 1) { eval('var arguments = 3'); return (() => arguments)(); })());
         print((function (b = () => arguments) { eval('var arguments = 3'); return typeof b(); })());
         print((function* (b = 1) { eval('var arguments = 3'); yield arguments; })().next().value);
         (async function (b = 1) { eval('var arguments = 3'); print(arguments); })();");
    assert_eq!(printed, "3\n3\n3\n3\nobject\n3\n3\n");
}
