//! What the front end refuses, and what the compiler makes of bindings and of the sites
//! that take feedback.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use luna_js::bytecode::{Code, Constant, Op, Operand, SlotKind, disassemble};
use luna_js::front::{Goal, MAX_NESTING};
use luna_js::heap::Ref;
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
fn an_early_error_oxc_reports_fails_before_any_code_runs() {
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

#[test]
fn a_source_nested_past_the_bound_fails_with_a_syntax_error_instead_of_overflowing() {
    let nested = |open: &str, depth: usize, inner: &str, close: &str| {
        format!("{}{inner}{}", open.repeat(depth), close.repeat(depth))
    };
    let bound = MAX_NESTING as usize;
    let shapes = [
        ("[", "1", "]"),
        ("(", "1", ")"),
        ("{", "", "}"),
        ("print(", "1", ")"),
        ("`${", "1", "}`"),
        ("!", "1", ""),
    ];
    for (open, inner, close) in shapes {
        // At the bound a source compiles and runs, on a test thread's stack.
        let mut host = Host::new();
        let fits = nested(open, bound, inner, close);
        let ran = host
            .run("test.js", &fits)
            .map_err(|thrown| host.describe(&thrown));
        assert_eq!(ran.map(|_| ()), Ok(()), "{open} nested {bound} deep");

        // Past it, and far past it, it is refused where it gets too deep.
        for depth in [bound + 1, 100_000] {
            let thrown = host
                .run("test.js", &nested(open, depth, inner, close))
                .unwrap_err();
            assert!(
                is_syntax_error(&mut host, &thrown),
                "{open} nested {depth} deep"
            );
            assert_eq!(
                host.describe(&thrown),
                "SyntaxError: the source is nested too deeply"
            );
            // The bracket or operator that goes one too deep.
            let column = ((bound + 1) * open.len()) as u32;
            assert_eq!(thrown.at, position(1, column), "{open} nested {depth} deep");
        }
    }

    // What nests without a bracket passes the scan, and the compiler refuses it where it
    // follows it too deep.
    let chains = [
        format!("{}1;", "typeof ".repeat(1100)),
        format!("var o = {{}};\no{};", ".a".repeat(1100)),
        format!("print{};", "()".repeat(1100)),
        format!("{}1;", "a => ".repeat(1100)),
    ];
    for source in &chains {
        let mut host = Host::new();
        let thrown = host.run("test.js", source).unwrap_err();
        assert_eq!(
            host.describe(&thrown),
            "SyntaxError: the source is nested too deeply"
        );
    }

    // Brackets in strings, comments and regular expressions nest nothing, and what is long
    // without being deep compiles: a sum, a chain of else-ifs, a member chain.
    let mut host = Host::new();
    let quiet = [
        format!(
            "var s = \"{}\" + '{}'; // {}\n/* {} */ print(s.length);",
            "(".repeat(1000),
            "[".repeat(1000),
            "{".repeat(1000),
            "(".repeat(1000)
        ),
        format!("var x = 1{};\nprint(x);", " + 1".repeat(20_000)),
        format!(
            "var n = 5000;\nif (n == 0) print(0);{}\n",
            (1..=5000)
                .map(|case| format!(" else if (n == {case}) print({case});"))
                .collect::<String>()
        ),
        format!(
            "var o = {{}}; o.p = o;\nprint(typeof o{});",
            ".p".repeat(900)
        ),
    ];
    for source in &quiet {
        let ran = host
            .run("test.js", source)
            .map_err(|thrown| host.describe(&thrown));
        assert_eq!(ran.map(|_| ()), Ok(()));
    }
    assert_eq!(host.take_output(), "2000\n20001\n5000\nobject\n");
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
        let property = ["GetField", "SetField", "GetElem", "SetElem", "In"];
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
