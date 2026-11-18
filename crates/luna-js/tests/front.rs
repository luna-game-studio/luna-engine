//! What the front end refuses, and what the compiler makes of bindings and of the sites
//! that take feedback.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use luna_js::bytecode::{Code, Constant, Op, Operand, SlotKind, disassemble};
use luna_js::front::Goal;
use luna_js::heap::Ref;
use luna_js::limits::NATIVE_STACK;
use luna_js::testing::Host;
use luna_js::{Exception, Position};

fn is_syntax_error(host: &mut Host, thrown: &Exception) -> bool {
    host.describe(thrown).starts_with("SyntaxError: ")
}

fn position(line: u32, column: u32) -> Option<Box<Position>> {
    let source = "test.js".to_string();
    Some(Box::new(Position {
        source,
        line,
        column,
    }))
}

#[test]
fn a_syntax_error_names_its_line_and_column() {
    let mut host = Host::new();
    let thrown = host
        .run("test.js", "var a = 1;\nvar b = 2;\n  var = 3;\n")
        .unwrap_err();
    assert!(is_syntax_error(&mut host, &thrown));
    assert_eq!(thrown.at, position(3, 7));
    assert!(host.describe(&thrown).starts_with("SyntaxError: "));

    // Columns count UTF-16 code units, and a module is parsed as one.
    let thrown = host.run("test.js", "var s = '\u{1F600}é'; )").unwrap_err();
    assert_eq!(thrown.at, position(1, 16));
    let thrown = host
        .rt
        .compile("test.js", "var a;\nvar await = 1;", Goal::Module)
        .err()
        .unwrap();
    assert!(is_syntax_error(&mut host, &thrown));
    assert_eq!(thrown.at, position(2, 5));
    let thrown = host
        .rt
        .compile("test.js", "export var a;", Goal::Script)
        .err()
        .unwrap();
    assert_eq!(thrown.at, position(1, 1));
}

#[test]
fn an_early_error_fails_before_any_code_runs() {
    let early = [
        "print('ran');\nlet a; let a;",
        "print('ran');\nlet b; var b;",
        "print('ran');\nconst c;",
        "print('ran');\nbreak;",
        "print('ran');\nlabel: label: ;",
        "print('ran');\ncontinue missing;",
        "'use strict'; print('ran');\nwith (print) {}",
        "'use strict'; print('ran');\nvar eval;",
        "'use strict'; print('ran');\ndelete print;",
        "'use strict'; print('ran');\n010;",
        "print('ran');\n1 = 2;",
        "print('ran');\n({a: 1} = 1, {b} = 2, {a: 1});\n({a = 1});",
        "print('ran');\n/(/;",
        "print('ran');\nnew.target;",
    ];
    for source in early {
        let mut host = Host::new();
        let thrown = host.run("test.js", source).unwrap_err();
        assert!(is_syntax_error(&mut host, &thrown), "{source}");
        assert_eq!(thrown.at.as_ref().map(|at| at.line), Some(2), "{source}");
        assert_eq!(host.take_output(), "", "{source}");
    }
}

/// Sources that nest `depth` levels of one construct: a head, `open` repeated, `inner`,
/// and `close` repeated. A `#` in `open` is the level's number.
const CHAINS: [(&str, &str, &str, &str, &str); 43] = [
    ("parentheses", "var x = ", "(", "1", ")"),
    ("brackets", "var x = ", "[", "1", "]"),
    ("blocks", "", "{", "", "}"),
    ("object literals", "var x = ", "{a:", "1", "}"),
    ("calls", "", "print(", "1", ")"),
    ("templates", "var x = ", "`${", "1", "}`"),
    ("functions", "", "function f() {", "", "}"),
    ("arrow bodies", "var f = ", "() => {", "", "}"),
    ("not", "var x = ", "!", "1", ""),
    ("typeof", "var x = ", "typeof ", "1", ""),
    ("void", "var x = ", "void ", "1", ""),
    ("delete", "var x = ", "delete ", "1", ""),
    ("new", "var x = ", "new ", "Object", ""),
    ("labels", "", "l#: ", "1;", ""),
    ("sums", "var x = 1", "", "", "+1"),
    ("members", "var x = this", "", "", ".x"),
    ("call chains", "var x = print", "", "", "()"),
    ("assignments", "var a; ", "a = ", "1", ""),
    ("arrows", "var f = ", "a => ", "1", ""),
    ("conditionals", "var x = ", "1 ? 1 : ", "1", ""),
    ("exponents", "var x = ", "1 ** ", "1", ""),
    ("ifs", "", "if (1) ", "1;", ""),
    ("else ifs", "if (0) 0;", "", "", " else if (0) 0;"),
    ("do-whiles", "", "do ", "1;", " while (0);"),
    ("whiles", "", "while (0) ", "1;", ""),
    (
        "class heritages",
        "var C = ",
        "class extends ",
        "Object",
        " {}",
    ),
    ("spreads", "", "print(...[", "1", "])"),
    ("array patterns", "var ", "[", "a", "]"),
    ("object patterns", "var ", "{a:", "b", "}"),
    ("regular expression groups", "var r = /", "(", "a", ")"),
    (
        "a division after an object literal",
        "var x = {} / ",
        "(",
        "1",
        ")",
    ),
    (
        "a division after a postfix increment",
        "var y = 0; var x = y++ / ",
        "(",
        "1",
        ")",
    ),
    (
        "a division after a function expression",
        "var x = function () {} / ",
        "(",
        "1",
        ")",
    ),
    ("negations", "var x = ", "-", "1", ""),
    ("classes", "", "class C# { m() { ", "", "} }"),
    ("class fields", "", "class C# { x = () => { ", "", "} }"),
    ("static blocks", "", "class C# { static { ", "", "} }"),
    ("yields", "function* g() { ", "yield ", "1 }", ""),
    ("generator methods", "", "({ *m() { ", "", "} });"),
    ("awaits", "async function f() { ", "await ", "1 }", ""),
    ("async arrows", "var f = ", "async () => ", "1", ""),
    (
        "for await",
        "async function f() { ",
        "for await (x of a) ",
        "1; }",
        "",
    ),
    (
        "async generator methods",
        "",
        "({ async *m() { ",
        "",
        "} });",
    ),
];

fn chain((_, head, open, inner, close): (&str, &str, &str, &str, &str), depth: usize) -> String {
    let repeated = |text: &str| -> String {
        (0..depth)
            .map(|level| text.replace('#', &level.to_string()))
            .collect()
    };
    let tail = match (head, close) {
        ("var ", "]") => " = []",
        ("var ", "}") => " = {}",
        ("var r = /", _) => "/;",
        _ => "",
    };
    format!("{head}{}{inner}{}{tail}", repeated(open), repeated(close))
}

const TOO_DEEP: &str = "SyntaxError: the source is nested too deeply";

/// Compiles `source` on a thread with the stack a runtime publishes it needs, and returns
/// the error.
fn compile_on_the_published_stack(source: String) -> Result<(), String> {
    std::thread::Builder::new()
        .stack_size(NATIVE_STACK)
        .spawn(move || {
            let mut host = Host::new();
            let compiled = host.rt.compile("test.js", &source, Goal::Script);
            compiled
                .map(|_| ())
                .map_err(|thrown| host.describe(&thrown))
        })
        .unwrap()
        .join()
        .unwrap()
}

fn too_deep(source: String) -> bool {
    compile_on_the_published_stack(source) == Err(TOO_DEEP.to_string())
}

#[test]
fn a_source_nested_past_the_bound_fails_with_a_syntax_error_instead_of_overflowing() {
    for shape in CHAINS {
        let name = shape.0;
        // Shallow, it compiles (or fails for a reason of its own).
        let shallow = compile_on_the_published_stack(chain(shape, 50));
        assert_ne!(shallow, Err(TOO_DEEP.to_string()), "{name} 50 deep");
        // Far too deep, it is refused before anything recurses that far.
        assert!(too_deep(chain(shape, 100_000)), "{name} 100,000 deep");
        // The deepest it takes compiles on the published stack.
        let (mut fits, mut refused) = (50, 100_000);
        while refused - fits > 1 {
            let middle = (fits + refused) / 2;
            match too_deep(chain(shape, middle)) {
                false => fits = middle,
                true => refused = middle,
            }
        }
        assert!(fits >= 100, "{name} is refused at {refused} deep");
    }
}

#[test]
fn the_longest_chains_and_the_deepest_pattern_compile_on_the_stack_the_deepest_compile_takes() {
    // A call chain's links, a `&&` chain's terms and a pattern's groups, each as many as
    // the bound lets through with a statement around them.
    let sources = [
        format!("f{}", "()".repeat(1020)),
        format!("a{}", "&&a".repeat(1020)),
        format!("/{}a{}/", "(".repeat(1020), ")".repeat(1020)),
    ];
    for source in sources {
        let compiled = std::thread::Builder::new()
            .stack_size(luna_js::front::DEEPEST_COMPILE_STACK)
            .spawn(move || {
                let mut host = Host::new();
                let compiled = host.rt.compile("test.js", &source, Goal::Script);
                compiled
                    .map(|_| ())
                    .map_err(|thrown| host.describe(&thrown))
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(compiled, Ok(()));
    }
}

/// Nests whose levels the compile recurses deeper for than `CHAINS`' do: optional and
/// `async` calls, and a direct eval at the bottom of scopes, whose scopes the compile walks.
const COSTLY: [(&str, &str, &str, &str, &str); 8] = [
    ("optional calls", "", "a?.(", "1", ")"),
    ("optional calls of eval", "", "eval?.(", "1", ")"),
    ("optional elements", "", "a?.[", "1", "]"),
    ("async calls", "", "async(", "1", ")"),
    ("blocks around an eval", "", "{", "eval('');", "}"),
    ("withs around an eval", "", "with (a) ", "eval('');", ""),
    (
        "functions around an eval",
        "",
        "function f() {",
        "eval('');",
        "}",
    ),
    ("arrows around an eval", "", "() => {", "eval('');", "}"),
];

/// The deepest `shape` nests that the parser takes as `goal`, or `None` when it takes none.
fn deepest_admitted(
    shape: (&str, &str, &str, &str, &str),
    goal: luna_js::syntax::Goal,
) -> Option<usize> {
    use luna_js::syntax::{Arena, Context, Error, Source, Unbounded, parse};
    let parses = |depth: usize| {
        let text = chain(shape, depth);
        let source = Source::new(&text).unwrap();
        let arena = Arena::new();
        match parse(&arena, &source, goal, &Context::default(), &mut Unbounded) {
            Ok(_) => Some(true),
            Err(Error::Syntax(error)) if error.message.contains("nested too deeply") => Some(false),
            Err(_) => None,
        }
    };
    parses(1)?;
    let (mut fits, mut refused) = (1, 2048);
    while refused - fits > 1 {
        let middle = (fits + refused) / 2;
        match parses(middle) {
            Some(false) => refused = middle,
            _ => fits = middle,
        }
    }
    Some(fits)
}

/// In the child: every nest at the deepest the parser takes, compiled as a script and as a
/// module on a thread of the stack the deepest compile is said to take.
#[test]
fn every_nest_at_the_bound_in_a_child() {
    if std::env::var_os("LUNA_TEST_CHILD").is_none() {
        return;
    }
    for shape in CHAINS.iter().chain(&COSTLY) {
        for (goal, parsed) in [
            (Goal::Script, luna_js::syntax::Goal::Script),
            (Goal::Module, luna_js::syntax::Goal::Module),
        ] {
            let Some(depth) = deepest_admitted(*shape, parsed) else {
                continue;
            };
            let source = chain(*shape, depth);
            // Printed first: an overflow ends the child after it.
            println!("{} as {goal:?}, {depth} deep", shape.0);
            let compiled = std::thread::Builder::new()
                .stack_size(luna_js::front::DEEPEST_COMPILE_STACK)
                .spawn(move || {
                    let mut host = Host::new();
                    let compiled = host.rt.compile("test.js", &source, goal);
                    compiled
                        .map(|_| ())
                        .map_err(|thrown| host.describe(&thrown))
                })
                .unwrap()
                .join()
                .unwrap();
            println!("compiled: {compiled:?}");
        }
    }
}

#[test]
fn every_nest_at_the_bound_compiles_on_the_stack_the_deepest_compile_takes() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "every_nest_at_the_bound_in_a_child",
            "--nocapture",
        ])
        .env("LUNA_TEST_CHILD", "1")
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    // Each compiled, or failed for a reason of its own, never out of stack.
    assert!(text.matches("compiled: ").count() > CHAINS.len(), "{text}");
    assert!(!text.contains("RangeError"), "{text}");
}

/// What wraps an expression, before and after it.
const AROUND_EXPRESSIONS: &[(&str, &str)] = &[
    ("(", ")"),
    ("[", "]"),
    ("{a:", "}"),
    ("f(", ")"),
    ("`${", "}`"),
    ("`a${b}c${", "}d`"),
    ("!", ""),
    ("-", ""),
    ("~", ""),
    ("+\n", ""),
    ("typeof ", ""),
    ("void ", ""),
    ("delete ", ""),
    ("new ", ""),
    ("await ", ""),
    ("yield ", ""),
    ("...", ""),
    ("a = ", ""),
    ("a\n= ", ""),
    ("a ||= ", ""),
    ("a ? b : ", ""),
    ("a ? ", " : b"),
    ("a\n? b\n: ", ""),
    ("a ** ", ""),
    ("a ?? ", ""),
    ("a + ", ""),
    ("a, ", ""),
    ("x => ", ""),
    ("x =>\n", ""),
    ("(a, b) => ", ""),
    ("async x => ", ""),
    ("{} / (", ")"),
    ("a++ / (", ")"),
    ("/x/g.y = ", ""),
    ("a.b(", ")"),
    ("a[", "]"),
    ("a?.(", ")"),
    ("a?.[", "]"),
    ("{['k']:", "}"),
    ("{...", "}"),
    ("[...", "]"),
];

/// What wraps a statement, before and after it; a `#` is the level's number.
const AROUND_STATEMENTS: &[(&str, &str)] = &[
    ("if (a) ", ""),
    ("if (a)\n", ""),
    ("if (a) {} else ", ""),
    ("if (a) b; else ", ""),
    ("while (0) ", ""),
    ("do ", " while (0);"),
    ("do\n", "\nwhile (0)"),
    ("for (;;) ", ""),
    ("for (x in a) ", ""),
    ("for (x of a) ", ""),
    ("with (a) ", ""),
    ("l#: ", ""),
    ("label#:\n", ""),
    ("{", "}"),
    ("{} ", ""),
    ("x\n", ""),
    ("a = 1\n", ""),
    ("function f() {", "}"),
    ("class C { m() {", "} }"),
    ("try {", "} finally {}"),
    ("switch (a) { case 1: ", "}"),
];

#[test]
fn random_nests_of_every_construct_compile_or_are_refused_on_the_published_stack() {
    // SplitMix64.
    let mut state = 0u64;
    let mut next = move |below: usize| {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % below as u64) as usize
    };
    for _ in 0..2000 {
        // A few constructs, each level one of them, about as deep as the bounds.
        let kinds = 1 + next(4);
        let mut expressions: Vec<_> = (0..kinds)
            .map(|_| AROUND_EXPRESSIONS[next(AROUND_EXPRESSIONS.len())])
            .collect();
        expressions.push(("(function () {", "})"));
        let statements: Vec<_> = (0..kinds)
            .map(|_| AROUND_STATEMENTS[next(AROUND_STATEMENTS.len())])
            .collect();
        let (mut source, mut after) = (String::new(), Vec::new());
        let mut among_statements = true;
        for level in 0..100 + next(1100) {
            let (before, behind) = match among_statements {
                true if next(8) == 0 => ("x = ", ";"),
                true => statements[next(statements.len())],
                false => expressions[next(expressions.len())],
            };
            among_statements = match among_statements {
                true => before != "x = ",
                false => before == "(function () {",
            };
            source.push_str(&before.replace('#', &level.to_string()));
            after.push(behind);
        }
        source.push_str(if among_statements { "1;" } else { "1" });
        after
            .into_iter()
            .rev()
            .for_each(|behind| source.push_str(behind));
        // It compiles, or fails for any reason, but never overflows the stack.
        std::thread::Builder::new()
            .stack_size(NATIVE_STACK)
            .spawn(move || {
                let mut host = Host::new();
                for goal in [Goal::Script, Goal::Module] {
                    let _ = host.rt.compile("test.js", &source, goal);
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}

#[test]
fn what_is_long_without_being_deep_compiles() {
    let mut host = Host::new();
    // Brackets in strings, comments and regular expressions nest nothing; statements one
    // after another nest nothing, with or without semicolons; nor do long lists.
    let quiet = [
        format!(
            "var s = \"{}\" + '{}'; // {}\n/* {} */ print(s.length);",
            "(".repeat(5000),
            "[".repeat(5000),
            "{".repeat(5000),
            "(".repeat(5000),
        ),
        format!("var x = 0;\n{}print(x);", "x = x + 1\n".repeat(20_000)),
        format!(
            "var x = 0;\n{}print(x);",
            "if (x >= 0) { x = x + 1 }\n".repeat(20_000)
        ),
        format!(
            "var x = 0;\n{}print(x);",
            "if (x >= 0) x = x + 1; else x = 0;".repeat(20_000)
        ),
        format!("var a = [{}];\nprint(a.length);", "[1, 2], ".repeat(20_000)),
        format!(
            "var o = {{{}}};\nprint(typeof o);",
            (0..20_000)
                .map(|i| format!("p{i}: {{ q: 1 }}, "))
                .collect::<String>()
        ),
        format!("var x = 1{};\nprint(x);", " + 1".repeat(500)),
        format!(
            "var n = 500;\nif (n == 0) print(0);{}\n",
            (1..=500)
                .map(|case| format!(" else if (n == {case}) print({case});"))
                .collect::<String>()
        ),
        format!(
            "var o = {{}}; o.p = o;\nprint(typeof o{});",
            ".p".repeat(900)
        ),
    ];
    for source in quiet {
        let ran = compile_on_the_published_stack(source.clone());
        assert_eq!(ran, Ok(()), "{}", &source[..60]);
        let ran = host
            .run("test.js", &source)
            .map_err(|thrown| host.describe(&thrown));
        assert_eq!(ran.map(|_| ()), Ok(()));
    }
    assert_eq!(
        host.take_output(),
        "10000\n20000\n20000\n20000\n20000\nobject\n501\n500\nobject\n"
    );
    // Nor do a regular expression's brackets in a class.
    assert!(!too_deep(format!("var r = /[(]{}/;", "[(]".repeat(5000))));
}

#[test]
fn a_slash_after_yield_parses_where_the_scan_refused_it() {
    let mut host = Host::new();
    for source in [
        "var yield = 4, a = 2, g = 1; print(yield / a / g);",
        "var await = 4, a = 2, g = 1; print(await /a/g);",
        "var await = 4; print(await / (2) / 1);",
        "var yield = 8; print(yield / [2][0] / 2);",
        "var await = 4; print(await / ')'.length / 1);",
    ] {
        if let Err(thrown) = host.run("test.js", source) {
            panic!("{source}: {}", host.describe(&thrown));
        }
    }
    assert_eq!(host.take_output(), "2\n2\n2\n2\n4\n");
}

/// What `source` prints, or the error it ends with.
fn ran(source: &str) -> String {
    let mut host = Host::new();
    match host.run("test.js", source) {
        Ok(_) => host.take_output(),
        Err(thrown) => format!("{}{}", host.take_output(), host.describe(&thrown)),
    }
}

#[test]
fn delete_of_an_optional_chain_deletes_what_it_reaches_or_gives_true() {
    let printed = ran("var o = { b: { c: 1 }, k: 2 }, none = null, n = 0;
         print(delete o?.b.c, 'c' in o.b, delete o?.['k'], 'k' in o);
         print(delete none?.b, delete none?.[n++], delete none?.b.c, n);");
    assert_eq!(printed, "true false true false\ntrue true true 0\n");
}

#[test]
fn an_assignment_to_a_call_runs_the_call_and_throws_a_reference_error_in_sloppy_code() {
    let source = "var calls = 0, right = 0;
        function f() { calls++; return {}; }
        try { f() = right++; } catch (e) { print(e instanceof ReferenceError, calls, right); }";
    assert_eq!(ran(source), "true 1 0\n");
}

#[test]
fn an_assignment_to_a_call_compound_and_update_and_for_in_too() {
    for (text, calls) in [
        ("f() += right++;", 1),
        ("f()++;", 1),
        ("--f();", 1),
        ("for (f() in { a: 1 });", 1),
        ("for (f() of [1]);", 1),
        ("for (f() in {});", 0),
    ] {
        let source = format!(
            "var calls = 0, right = 0;
            function f() {{ calls++; return {{}}; }}
            try {{ {text} print('no error'); }}
            catch (e) {{ print(e instanceof ReferenceError, calls, right); }}"
        );
        let printed = ran(&source);
        let thrown = format!("true {calls} 0\n");
        let expected = if text.contains("in {}") {
            "no error\n"
        } else {
            &thrown
        };
        assert_eq!(printed, expected, "{text}");
    }
}

#[test]
fn an_assignment_to_a_call_is_a_syntax_error_in_strict_code() {
    for text in [
        "f() = 1;",
        "f() += 1;",
        "f()++;",
        "for (f() in o);",
        "f() &&= 1;",
    ] {
        let printed = ran(&format!("'use strict'; print('ran'); {text}"));
        assert!(printed.starts_with("SyntaxError: "), "{text}: {printed}");
    }
    let printed = ran("print('ran'); f() ??= 1;");
    assert!(printed.starts_with("SyntaxError: "), "{printed}");
}

/// Each instruction of `code` and of the functions nested in it.
fn instructions(code: &Ref<Code>, into: &mut Vec<(Ref<Code>, Op, [u32; 6])>) {
    let mut pc = 0;
    while pc < code.bytes.len() {
        let (op, operands, next) = code.decode(pc);
        into.push((code.clone(), op, operands));
        pc = next;
    }
    for constant in &code.constants {
        if let Constant::Code(nested) = constant {
            instructions(nested, into);
        }
    }
}

#[test]
fn a_binding_no_closure_captures_lives_in_a_register() {
    let mut host = Host::new();
    let source = "{ let a = 1; const b = a + 1; var c = b * 2; for (let i = 0; i < 2; i++) { c += i; } print(a, b, c); }";
    let code = host
        .rt
        .compile("test.js", source, Goal::Script)
        .ok()
        .unwrap();
    let listing = disassemble(&host.rt, &code);
    assert!(
        !listing.contains("Ref"),
        "no variable reference in:\n{listing}"
    );
    // The block's bindings are registers: the sum reads and writes them directly.
    assert!(listing.contains("Add r1, r0, r"), "{listing}");
    assert!(
        !listing.contains("LoadUninit"),
        "no access needs the marker:\n{listing}"
    );

    // A binding read before its declaration keeps the marker, and the read checks it.
    let early = "{ print(typeof a); let a = 1; }";
    let code = host
        .rt
        .compile("test.js", early, Goal::Script)
        .ok()
        .unwrap();
    let listing = disassemble(&host.rt, &code);
    assert!(
        listing.contains("LoadUninit r0") && listing.contains("CheckInit r0, a"),
        "{listing}"
    );
}

#[test]
fn every_property_call_and_operator_site_has_a_feedback_slot() {
    let mut host = Host::new();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts/operators.js");
    let source = fs::read_to_string(path).unwrap();
    let code = host
        .rt
        .compile("operators.js", &source, Goal::Script)
        .ok()
        .unwrap();
    let mut all = Vec::new();
    instructions(&code, &mut all);

    // The instructions that read or write a property, call, or apply an operator.
    let with_slot = |op: Op| {
        let name = op.name();
        let operator = [
            "Add",
            "Sub",
            "Mul",
            "Div",
            "Mod",
            "Exp",
            "BitAnd",
            "BitOr",
            "BitXor",
            "Shl",
            "Shr",
            "UShr",
            "Eq",
            "Ne",
            "StrictEq",
            "StrictNe",
            "Lt",
            "Le",
            "Gt",
            "Ge",
            "Neg",
            "Plus",
            "BitNot",
            "Inc",
            "Dec",
            "ToNumeric",
        ];
        let property = [
            "GetField",
            "SetField",
            "GetElem",
            "SetElem",
            "In",
            "DefineField",
        ];
        let global = ["GetGlobal", "GetGlobalOrUndefined", "SetGlobal"];
        let call = ["Call", "Construct", "TailCall"];
        if operator.contains(&name) {
            Some(SlotKind::Operator)
        } else if property.contains(&name) {
            Some(SlotKind::Property)
        } else if global.contains(&name) {
            Some(SlotKind::Global)
        } else if call.contains(&name) {
            Some(SlotKind::Call)
        } else {
            (name == "InstanceOf").then_some(SlotKind::InstanceOf)
        }
    };
    let (mut slots, mut kinds) = (BTreeSet::new(), BTreeSet::new());
    let mut sites = 0;
    for (code, op, operands) in &all {
        let expected = with_slot(*op);
        assert_eq!(op.slot(), expected, "{}", op.name());
        let Some(kind) = expected else { continue };
        // The slot is the last operand, of the kind the instruction needs, and its own.
        let last = op.operands().len() - 1;
        assert_eq!(op.operands()[last], Operand::Slot, "{}", op.name());
        let slot = operands[last];
        assert_eq!(code.feedback[slot as usize], kind, "{}", op.name());
        assert!(slots.insert(slot), "slot {slot} is used twice");
        kinds.insert(format!("{kind:?}"));
        sites += 1;
    }
    assert_eq!(
        sites,
        code.feedback.len(),
        "a slot for each site and no other"
    );
    assert_eq!(slots.last(), Some(&(sites as u32 - 1)));
    assert_eq!(
        kinds.len(),
        5,
        "the script has a site of every kind: {kinds:?}"
    );
    assert!(sites > 300, "{sites} sites");
    assert!(disassemble(&host.rt, &code).contains("#"));
}

#[test]
fn a_constant_is_found_without_comparing_it_with_every_other() {
    // How long a script of `count` statements takes to compile, each with a constant of
    // its own.
    let compile = |count: usize, statement: &dyn Fn(usize) -> String| {
        let source: String = (0..count).map(statement).collect();
        let mut host = Host::new();
        let started = Instant::now();
        assert!(host.rt.compile("test.js", &source, Goal::Script).is_ok());
        started.elapsed()
    };
    let kinds: [(&str, &dyn Fn(usize) -> String); 3] = [
        ("strings", &|index| format!("void 's{index}';\n")),
        ("numbers", &|index| format!("{index}.5;\n")),
        ("property names", &|index| format!("this.p{index};\n")),
    ];
    for (kind, statement) in kinds {
        let (few, many) = (compile(25_000, statement), compile(100_000, statement));
        // Four times the constants take about four times as long when each is looked up,
        // and sixteen times when each is compared with all before it.
        let bound = 10 * few.max(Duration::from_millis(20));
        assert!(
            many < bound,
            "{kind}: 25,000 in {few:?}, 100,000 in {many:?}"
        );
    }
}

/// Whether `source` compiles as `goal`.
fn compiles(source: &str, goal: Goal) -> bool {
    let mut host = Host::new();
    host.rt.compile("test.js", source, goal).is_ok()
}

#[test]
fn html_like_comments_are_syntax_errors_in_modules() {
    for source in ["<!-- a comment\nvar a;", "var a;\n--> a comment\nvar b;"] {
        assert!(compiles(source, Goal::Script), "{source}");
        assert!(!compiles(source, Goal::Module), "{source}");
    }
}

#[test]
fn legacy_octal_literals_and_escapes_are_syntax_errors_in_strict_code_and_templates() {
    for source in [
        "var a = 010;",
        "var a = 08;",
        "var a = '\\101';",
        "var a = '\\08';",
    ] {
        assert!(compiles(source, Goal::Script), "{source}");
        assert!(
            !compiles(&format!("'use strict'; {source}"), Goal::Script),
            "{source}"
        );
        assert!(!compiles(source, Goal::Module), "{source}");
    }
    for source in ["var a = `\\101`;", "var a = `\\01`;"] {
        assert!(!compiles(source, Goal::Script), "{source}");
    }
    // A tagged template takes the escape as a cooked `undefined`.
    assert!(compiles("var a = String.raw`\\101`;", Goal::Script));
}

#[test]
fn a_duplicate_proto_key_in_a_literal_is_a_syntax_error_but_not_in_a_destructuring_pattern() {
    let early = [
        "var o = { __proto__: 1, __proto__: 2 };",
        "var o = { __proto__: 1, '__proto__': 2 };",
        "var o = { \"__proto__\": 1, __proto__: 2 };",
    ];
    for source in early {
        assert!(!compiles(source, Goal::Script), "{source}");
    }
    let allowed = [
        "var o = { __proto__: 1, ['__proto__']: 2 };",
        "var __proto__; var o = { __proto__, __proto__: 2 };",
        "var o = { __proto__: 1, __proto__() {} };",
        "var a, b; ({ __proto__: a, __proto__: b } = {});",
        "var a, b; [{ __proto__: a, __proto__: b }] = [{}];",
        "for ({ __proto__: a, __proto__: b } of []) ;",
    ];
    for source in allowed {
        assert!(compiles(source, Goal::Script), "{source}");
    }
}
