//! The text the parser reads: WTF-8, positions in UTF-16 code units, slices for
//! `Function.prototype.toString`, and the bound on its length.

use luna_js::syntax::ast::{Expression, Statement};
use luna_js::syntax::{
    Arena, Context, Goal, LineColumn, Parsed, Source, SourceError, Unbounded, parse,
};

fn parsed<'a>(arena: &'a Arena, source: &'a Source<'_>) -> Parsed<'a> {
    let context = Context::default();
    parse(arena, source, Goal::Script, &context, &mut Unbounded).unwrap()
}

fn at(line: u32, column: u32) -> LineColumn {
    LineColumn { line, column }
}

/// Where `needle` starts in `source`'s text.
fn offset(source: &Source<'_>, needle: &str) -> u32 {
    let text = source.text();
    let at = text
        .windows(needle.len())
        .position(|w| w == needle.as_bytes());
    at.expect("the needle is in the text") as u32
}

#[test]
fn a_lone_surrogate_is_three_bytes_and_one_utf16_column() {
    let units: Vec<u16> = "'a\u{0}b'; x;"
        .encode_utf16()
        .map(|unit| if unit == 0 { 0xD800 } else { unit })
        .collect();
    let source = Source::from_utf16(&units).unwrap();
    assert_eq!(&source.text()[..6], b"'a\xED\xA0\x80b");
    assert_eq!(source.len(), 11);
    let x = offset(&source, "x");
    assert_eq!(x, 9);
    assert_eq!(source.position(x), at(1, 8));
    let arena = Arena::new();
    let parsed = parsed(&arena, &source);
    assert_eq!(parsed.program.position(x), at(1, 8));
    assert_eq!(source.to_utf16(0, 7), [0x27, 0x61, 0xD800, 0x62, 0x27]);

    // A pair of surrogates is one code point of four bytes, and Latin-1 takes two bytes past
    // ASCII.
    let pair = Source::from_utf16(&[0xD83D, 0xDE00]).unwrap();
    assert_eq!(pair.text(), "\u{1F600}".as_bytes());
    let latin1 = Source::from_latin1(b"\xE9;").unwrap();
    assert_eq!(latin1.text(), "\u{E9};".as_bytes());
    // Bytes that are no WTF-8 are refused: a surrogate pair written as two halves, and
    // bytes that are not UTF-8 at all.
    let halves = b"'\xED\xA0\xBD\xED\xB8\x80'";
    assert_eq!(
        Source::from_wtf8(halves).err(),
        Some(SourceError::NotWtf8(1))
    );
    assert_eq!(
        Source::from_wtf8(b"a\xFF").err(),
        Some(SourceError::NotWtf8(1))
    );
    assert!(Source::from_wtf8(b"'\xED\xA0\x80'").is_ok());
}

#[test]
fn a_four_byte_sequence_is_two_columns() {
    let source = Source::new("var s = '\u{1F600}\u{E9}'; )").unwrap();
    let paren = offset(&source, ")");
    assert_eq!(source.position(paren), at(1, 16));
    let source = Source::new("'\u{1F600}'; x").unwrap();
    let x = offset(&source, "x");
    let arena = Arena::new();
    assert_eq!(parsed(&arena, &source).program.position(x), at(1, 7));
}

#[test]
fn every_line_terminator_starts_a_line() {
    let text = "a\nb\rc\r\nd\u{2028}e\u{2029}f /*\n*/ g `\n` + h; // \u{2028}i\nj";
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let parsed = parsed(&arena, &source);
    let expected = [
        ("a", at(1, 1)),
        ("b", at(2, 1)),
        ("c", at(3, 1)),
        ("d", at(4, 1)),
        ("e", at(5, 1)),
        ("f", at(6, 1)),
        ("g", at(7, 4)),
        ("h", at(8, 5)),
        ("i", at(9, 1)),
        ("j", at(10, 1)),
    ];
    for (needle, place) in expected {
        let offset = offset(&source, needle);
        assert_eq!(source.position(offset), place, "{needle} by scanning");
        assert_eq!(
            parsed.program.position(offset),
            place,
            "{needle} by the table"
        );
    }
    // The offset just past the text is on the last line.
    assert_eq!(parsed.program.position(source.len()), at(10, 2));
}

#[test]
fn a_function_s_source_text_is_its_slice() {
    let text = "var f = function g(a) { return a; };\nfunction h() {}\nvar k = (a, b) => a;\nclass C extends Object { static m() {} }";
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let parsed = parsed(&arena, &source);
    let slice = |start: u32, end: u32| {
        std::str::from_utf8(&source.text()[start as usize..end as usize])
            .unwrap()
            .to_string()
    };
    let body = &parsed.program.body;
    let Statement::VariableDeclaration(f) = &body[0] else {
        panic!("a var")
    };
    let Some(Expression::FunctionExpression(f)) = &f.declarations[0].init else {
        panic!("a function expression")
    };
    assert_eq!(
        slice(f.span.start, f.span.end),
        "function g(a) { return a; }"
    );
    let Statement::FunctionDeclaration(h) = &body[1] else {
        panic!("a function declaration")
    };
    assert_eq!(slice(h.span.start, h.span.end), "function h() {}");
    let Statement::VariableDeclaration(k) = &body[2] else {
        panic!("a var")
    };
    let Some(Expression::ArrowFunctionExpression(k)) = &k.declarations[0].init else {
        panic!("an arrow")
    };
    assert_eq!(slice(k.span.start, k.span.end), "(a, b) => a");
    let Statement::ClassDeclaration(c) = &body[3] else {
        panic!("a class")
    };
    assert_eq!(
        slice(c.span.start, c.span.end),
        "class C extends Object { static m() {} }"
    );
}

#[test]
#[cfg(target_pointer_width = "64")]
fn a_text_past_four_gib_is_refused_before_it_parses() {
    // Zeroed memory nobody writes stays unmapped, so this costs no 4 GiB.
    let huge = vec![0u8; (u32::MAX as usize) + 1];
    assert_eq!(Source::from_wtf8(&huge).err(), Some(SourceError::TooLong));
    assert!(Source::from_wtf8(&huge[..1000]).is_ok());
}
