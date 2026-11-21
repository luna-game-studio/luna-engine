use luna_js_syntax::ast::{Expression, NumberBase, Statement};
use luna_js_syntax::{Arena, Context, Goal, Source, Unbounded, parse};

#[test]
fn numeric_literals_keep_their_radix_and_round_to_the_nearest_double() {
    use NumberBase::*;

    let cases: [(&str, f64, NumberBase); 14] = [
        ("0x1F", 31.0, Hex),
        ("1_000", 1000.0, Decimal),
        ("0.1", 0.1, Decimal),
        ("1e-7", 1e-7, Decimal),
        ("010", 8.0, LegacyOctal),
        ("08.5", 8.5, LegacyOctal),
        (".5e1", 5.0, Decimal),
        ("0b101", 5.0, Binary),
        ("0o17", 15.0, Octal),
        ("9007199254740993", 9007199254740992.0, Decimal),
        ("0x20_0000_0000_0001", 9007199254740992.0, Hex),
        ("0x20_0000_0000_0003", 9007199254740996.0, Hex),
        ("2.2250738585072011e-308", 2.225073858507201e-308, Decimal),
        ("1e400", f64::INFINITY, Decimal),
    ];
    for (text, want, base) in cases {
        let source = Source::new(text).unwrap();
        let arena = Arena::new();
        let parsed = parse(
            &arena,
            &source,
            Goal::Script,
            &Context::default(),
            &mut Unbounded,
        )
        .unwrap();
        let Statement::ExpressionStatement(statement) = &parsed.program.body[0] else {
            panic!("expected expression statement for {text}");
        };
        let Expression::NumericLiteral(literal) = &statement.expression else {
            panic!("expected numeric literal for {text}");
        };
        assert_eq!(literal.value.to_bits(), want.to_bits(), "{text}");
        assert_eq!((literal.raw, literal.base), (text, base));
    }
}
