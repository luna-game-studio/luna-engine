//! The lexer, as the parser drives it: regular expressions and template parts read where
//! the grammar wants them, line breaks on tokens, numbers, Annex B's comments and octals,
//! identifiers and strings with lone surrogates.

use luna_js::syntax::ast::{BinaryOperator, Expression, NumberBase, Statement, TemplateLiteral};
use luna_js::syntax::{Arena, Context, Cooked, Error, Goal, Parsed, Source, Unbounded, parse};

fn parse_as<'a>(
    arena: &'a Arena,
    source: &'a Source<'_>,
    goal: Goal,
) -> Result<Parsed<'a>, String> {
    let context = Context::default();
    parse(arena, source, goal, &context, &mut Unbounded).map_err(|error| match error {
        Error::Syntax(error) => error.message,
        Error::Exhausted(why) => format!("{why:?}"),
    })
}

fn parses(text: &str, goal: Goal) -> bool {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    parse_as(&arena, &source, goal).is_ok()
}

/// The expression of the only statement of `text`, a script.
fn with_expression<R>(text: &str, f: impl FnOnce(&Expression) -> R) -> R {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let parsed = parse_as(&arena, &source, Goal::Script).unwrap();
    let Statement::ExpressionStatement(statement) = &parsed.program.body[0] else {
        panic!("an expression statement: {text}")
    };
    f(&statement.expression)
}

#[test]
fn a_slash_after_an_operand_is_division_and_before_one_a_regular_expression() {
    with_expression("a / b / g", |expression| {
        let Expression::BinaryExpression(outer) = expression else {
            panic!()
        };
        assert_eq!(outer.operator, BinaryOperator::Division);
        assert!(matches!(outer.left, Expression::BinaryExpression(_)));
    });
    with_expression("x = /b/g", |expression| {
        let Expression::AssignmentExpression(assignment) = expression else {
            panic!()
        };
        let Expression::RegExpLiteral(regexp) = &assignment.right else {
            panic!()
        };
        assert_eq!((regexp.pattern, regexp.flags), (&b"b"[..], "g"));
    });
    // After a line break an operand still ends: `/` divides.
    with_expression("a\n/b/g", |expression| {
        assert!(matches!(expression, Expression::BinaryExpression(_)));
    });
    // A class in a pattern holds a `/`, and `/=` starts one too.
    with_expression("x = /[/]=/", |expression| {
        let Expression::AssignmentExpression(assignment) = expression else {
            panic!()
        };
        let Expression::RegExpLiteral(regexp) = &assignment.right else {
            panic!()
        };
        assert_eq!(regexp.pattern, b"[/]=");
    });
    with_expression("/=a/", |expression| {
        assert!(matches!(expression, Expression::RegExpLiteral(_)));
    });
    // `yield` takes an operand, and a block ends before a statement starts.
    assert!(parses("function* g() { yield /a/g; }", Goal::Script));
    assert!(parses("{} /a/g.exec('a');", Goal::Script));
    assert!(parses("x = y\n/a/g", Goal::Script));
    // Flags are letters, each once.
    assert!(!parses("/a/gg", Goal::Script));
    assert!(!parses("/a/x", Goal::Script));
    assert!(!parses("/a/\\u0067", Goal::Script));
    assert!(!parses("/a\n/", Goal::Script));
}

fn raws(template: &TemplateLiteral) -> Vec<String> {
    template
        .quasis
        .iter()
        .map(|quasi| String::from_utf8(quasi.raw.to_vec()).unwrap())
        .collect()
}

#[test]
fn a_template_s_parts_are_read_after_each_substitution() {
    with_expression("`a${1}b${`c${2}`}d`", |expression| {
        let Expression::TemplateLiteral(template) = expression else {
            panic!()
        };
        assert_eq!(raws(template), ["a", "b", "d"]);
        let Expression::TemplateLiteral(inner) = &template.expressions[1] else {
            panic!()
        };
        assert_eq!(raws(inner), ["c", ""]);
        assert!(template.quasis[2].tail && !template.quasis[1].tail);
    });
    // A `}` of an object in a substitution is the object's.
    with_expression("`${ {a: 1}.a }x`", |expression| {
        let Expression::TemplateLiteral(template) = expression else {
            panic!()
        };
        assert_eq!(raws(template), ["", "x"]);
    });
    // Cooked and raw values: line terminators read as line feeds.
    with_expression("`a\\n\\\nb\r\nc`", |expression| {
        let Expression::TemplateLiteral(template) = expression else {
            panic!()
        };
        let quasi = &template.quasis[0];
        assert_eq!(quasi.cooked(), Some(Cooked::Utf8("a\nb\nc".into())));
        assert_eq!(quasi.raw_value(), Cooked::Utf8("a\\n\\\nb\nc".into()));
    });
    // An invalid escape: an error untagged, no cooked value tagged.
    assert!(!parses("`\\u{110000}`", Goal::Script));
    with_expression("tag`\\unicode`", |expression| {
        let Expression::TaggedTemplateExpression(tagged) = expression else {
            panic!()
        };
        assert_eq!(tagged.quasi.quasis[0].cooked(), None);
    });
}

#[test]
fn a_line_break_before_a_token_is_on_the_token() {
    let source = Source::new("function f() { return\n1 }\na\n++b\nthrow\n").unwrap();
    let arena = Arena::new();
    assert_eq!(
        parse_as(&arena, &source, Goal::Script).err().as_deref(),
        Some("line break after throw")
    );
    let source = Source::new("function f() { return\n1 }\na\n++b").unwrap();
    let parsed = parse_as(&arena, &source, Goal::Script).unwrap();
    let Statement::FunctionDeclaration(f) = &parsed.program.body[0] else {
        panic!()
    };
    let body = &f.body.as_ref().unwrap().statements;
    let Statement::ReturnStatement(ret) = &body[0] else {
        panic!()
    };
    assert!(
        ret.argument.is_none(),
        "a semicolon is inserted after return"
    );
    assert_eq!(parsed.program.body.len(), 3, "a, then ++b");
    // No line break between an arrow's parameters and its `=>`.
    assert!(!parses("var f = (a)\n=> a", Goal::Script));
    assert!(parses("var f = (a) =>\na", Goal::Script));
    // A comment with a line terminator is a line break.
    assert!(parses("a /*\n*/ b", Goal::Script));
    assert!(!parses("a /* */ b", Goal::Script));
}

#[test]
fn numbers_take_luna_js_num_s_values_bit_for_bit() {
    let cases: [(&str, f64, NumberBase); 12] = [
        ("0x1F", 31.0, NumberBase::Hex),
        ("1_000", 1000.0, NumberBase::Decimal),
        ("0.1", 0.1, NumberBase::Decimal),
        ("1e-7", 1e-7, NumberBase::Decimal),
        ("010", 8.0, NumberBase::LegacyOctal),
        ("08.5", 8.5, NumberBase::LegacyOctal),
        (".5e1", 5.0, NumberBase::Decimal),
        ("0b101", 5.0, NumberBase::Binary),
        ("0o17", 15.0, NumberBase::Octal),
        ("9007199254740993", 9007199254740992.0, NumberBase::Decimal),
        (
            "2.2250738585072011e-308",
            2.225073858507201e-308,
            NumberBase::Decimal,
        ),
        ("1e400", f64::INFINITY, NumberBase::Decimal),
    ];
    for (text, value, base) in cases {
        with_expression(text, |expression| {
            let Expression::NumericLiteral(literal) = expression else {
                panic!("{text}")
            };
            assert_eq!(literal.value.to_bits(), value.to_bits(), "{text}");
            assert_eq!(
                literal.value.to_bits(),
                luna_js_num::parse_literal(text).to_bits()
            );
            assert_eq!((literal.raw, literal.base), (text, base), "{text}");
        });
    }
    with_expression("0x1Fn", |expression| {
        let Expression::BigIntLiteral(literal) = expression else {
            panic!()
        };
        assert_eq!((literal.raw, literal.base), ("0x1Fn", NumberBase::Hex));
    });
    for refused in [
        "1_", "1__0", "0_1", "0x_1", "1._5", "1e_5", "3in x", "01n", "1.5n", "1e3n", "0x", "1e",
    ] {
        assert!(!parses(refused, Goal::Script), "{refused}");
    }
}

#[test]
fn html_like_comments_are_comments_in_scripts_only() {
    let text = "x = 1 <!-- y\n--> z\n/* a\n*/ --> w\n";
    assert!(parses(text, Goal::Script));
    assert!(!parses(text, Goal::Module));
    assert!(parses("--> at the start", Goal::Script));
    // Not at a line's start, `x --> y` is `x-- > y`.
    with_expression("x --> y", |expression| {
        assert!(matches!(expression, Expression::BinaryExpression(_)));
    });
}

#[test]
fn legacy_octal_is_refused_in_strict_code() {
    for sloppy in ["010", "08", "'\\01'", "'\\8'", "function f() { '\\01'; }"] {
        assert!(parses(sloppy, Goal::Script), "{sloppy}");
        let strict = format!("'use strict'; {sloppy}");
        assert!(!parses(&strict, Goal::Script), "{strict}");
    }
    // A directive before "use strict" is strict code too.
    assert!(!parses(
        "function f() { '\\01'; 'use strict'; }",
        Goal::Script
    ));
    assert!(!parses("'\\01'; 'use strict';", Goal::Script));
    // A template has no octal escape at all.
    assert!(!parses("`\\01`", Goal::Script));
    assert!(parses("`\\0`", Goal::Script));
}

#[test]
fn an_identifier_escape_of_a_lone_surrogate_is_an_error() {
    assert!(!parses("var \\uD800 = 1;", Goal::Script));
    assert!(!parses("var a\\u{DC00} = 1;", Goal::Script));
    assert!(parses("var \\u{1D400} = 1;", Goal::Script));
    // An escaped reserved word is no identifier, an escaped contextual one is.
    assert!(!parses("var \\u0069f = 1;", Goal::Script));
    assert!(parses("var \\u0061sync = 1;", Goal::Script));
}

#[test]
fn a_string_with_a_lone_surrogate_cooks_to_code_units() {
    // Each string is the operand of `void`, since a string alone would be a directive.
    let value = |text: &str| {
        with_expression(&format!("void {text}"), |expression| {
            let Expression::UnaryExpression(unary) = expression else {
                panic!()
            };
            let expression = &unary.argument;
            let Expression::StringLiteral(literal) = expression else {
                panic!()
            };
            match literal.value() {
                Cooked::Utf8(text) => Cooked::Utf8(text.into_owned().into()),
                Cooked::Units(units) => Cooked::Units(units),
            }
        })
    };
    assert_eq!(value("'\\uD800'"), Cooked::Units(vec![0xD800]));
    assert_eq!(value("'\\uD83D\\uDE00'"), Cooked::Utf8("\u{1F600}".into()));
    assert_eq!(value("'a\\x41\\101\\u{42}'"), Cooked::Utf8("aAAB".into()));
    assert_eq!(value("'plain'"), Cooked::Utf8("plain".into()));
    // A lone surrogate in the text itself, as WTF-8.
    let mut units: Vec<u16> = "void '".encode_utf16().collect();
    units.extend([0xDC00, 0x27]);
    let source = Source::from_utf16(&units).unwrap();
    let arena = Arena::new();
    let parsed = parse_as(&arena, &source, Goal::Script).unwrap();
    let Statement::ExpressionStatement(statement) = &parsed.program.body[0] else {
        panic!()
    };
    let Expression::UnaryExpression(unary) = &statement.expression else {
        panic!()
    };
    let Expression::StringLiteral(literal) = &unary.argument else {
        panic!()
    };
    assert_eq!(literal.value(), Cooked::Units(vec![0xDC00]));
}

#[test]
fn identifier_characters_are_the_engine_s_id_start_and_id_continue() {
    for code in (0x80u32..0x110000).filter(|code| !(0xD800..0xE000).contains(code)) {
        let char = char::from_u32(code).unwrap();
        let start = format!("{char}");
        let part = format!("a{char}");
        let space = matches!(
            code,
            0xA0 | 0xFEFF | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000
        );
        if space {
            continue;
        }
        let is_start = luna_js::unicode::is_id_start(code);
        let is_part = luna_js::unicode::is_id_continue(code) || code == 0x200C || code == 0x200D;
        assert_eq!(
            parses(&start, Goal::Script),
            is_start,
            "U+{code:04X} starts an identifier"
        );
        assert_eq!(
            parses(&part, Goal::Script),
            is_part,
            "U+{code:04X} continues one"
        );
    }
}
