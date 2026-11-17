//! `Intl.Collator`, `Intl.Segmenter`, `String.prototype.localeCompare` and the locale case
//! mappings. The expected output of a script is what Node 24 prints for it, where its locale
//! data and ICU4X's agree; the comment beside a line says where they do not.

#![cfg(feature = "intl")]

use luna_js::embed::Host as Embedder;
use luna_js::testing::Host;

/// An embedder that answers `locale` as the default locale.
struct Speaks(&'static str);

impl Embedder for Speaks {
    fn default_locale(&mut self) -> String {
        self.0.to_string()
    }
}

/// What `source` prints in a host whose default locale is `locale`, after `show(f)`, which
/// prints what `f` returns or the kind of what it throws, `sorted(list, compare)`, an
/// insertion sort of a copy while luna-js has no `Array.prototype.sort`, `segs(it)`,
/// which prints the segments an iterator gives as `segment@index`, a `*` after a word-like
/// one, and `keys(o)`.
fn printed_in(locale: &'static str, source: &str) -> String {
    let prelude = r#"
        function show(f) { try { print(String(f())); } catch (e) { print(e.constructor.name); } }
        function sorted(list, compare) { var a = []; for (var k = 0; k < list.length; k++) a[k] = list[k]; for (var i = 1; i < a.length; i++) for (var j = i; j > 0 && compare(a[j - 1], a[j]) > 0; j--) { var t = a[j]; a[j] = a[j - 1]; a[j - 1] = t; } return a.join(" "); }
        function segs(it) { var out = [], r; while (!(r = it.next()).done) out.push(r.value.segment + (r.value.isWordLike ? "*" : "") + "@" + r.value.index); return out.join("|"); }
        function keys(o) { var out = []; for (var k in o) out.push(k + "=" + o[k]); return out.join(","); }
    "#;
    let mut host = Host::new();
    host.rt.set_host(Box::new(Speaks(locale)));
    if let Err(thrown) = host.run("test.js", &format!("{prelude}{source}")) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

fn printed(source: &str) -> String {
    printed_in("en-US", source)
}

#[test]
fn collator_orders_by_locale() {
    let source = r#"
        var words = ["z", "ä", "a", "b"];
        print(sorted(words, new Intl.Collator("de").compare), "/", sorted(words, new Intl.Collator("sv").compare));
    "#;
    assert_eq!(printed(source), "a ä b z / a b z ä\n");
}

#[test]
fn every_listed_collation_is_one_a_collator_takes() {
    // A locale CLDR tailors each collation for.
    let source = r#"
        var locales = ["en", "ar", "de", "es", "hi", "ko", "ln", "si", "sv", "zh"], listed = Intl.supportedValuesOf("collation"), refused = [];
        for (var i = 0; i < listed.length; i++) {
            var taken = false;
            for (var j = 0; j < locales.length; j++) if (new Intl.Collator(locales[j], { collation: listed[i] }).resolvedOptions().collation === listed[i]) taken = true;
            if (!taken) refused.push(listed[i]);
        }
        print(listed.length > 5, refused.join());
    "#;
    assert_eq!(printed(source), "true \n");
}

#[test]
fn collator_sensitivity_base_accent_case_and_variant_compare_as_the_spec_lists() {
    let source = r#"
        var s = ["base", "accent", "case", "variant"];
        for (var i = 0; i < s.length; i++) {
            var c = new Intl.Collator("en", { sensitivity: s[i] });
            print(s[i], c.compare("a", "á"), c.compare("a", "A"), c.compare("a", "b"), c.compare("á", "A"));
        }
    "#;
    assert_eq!(
        printed(source),
        "base 0 0 -1 0\naccent -1 0 -1 1\ncase 0 -1 -1 -1\nvariant -1 -1 -1 1\n"
    );
}

#[test]
fn collator_breaks_a_run_of_more_than_30_non_starters() {
    // A run of 30 non-starters or fewer reorders as canonical equivalence has it; a longer
    // one is broken after 30 as UAX #15's stream-safe format does, and marks on either side
    // of the break keep their places (Node gives 0 for the last).
    let source = r#"
        var c = new Intl.Collator("en"), t = "ཱི".repeat(100);
        print(c.compare("a" + t, "a" + t + "b"), c.compare("a" + t, "a" + t), c.compare("a" + "́".repeat(20) + "̖", "a̖" + "́".repeat(20)), c.compare("a" + "́".repeat(40) + "̖", "a̖" + "́".repeat(40)) !== 0);
    "#;
    assert_eq!(printed(source), "-1 0 0 true\n");
}

#[test]
fn collator_numeric_orders_digit_runs_by_value() {
    let source = r#"
        var items = ["item10", "item2", "item1"];
        print(sorted(items, new Intl.Collator("en", { numeric: true }).compare), "/", sorted(items, new Intl.Collator("en").compare), "/", sorted(items, new Intl.Collator("en-u-kn").compare));
    "#;
    assert_eq!(
        printed(source),
        "item1 item2 item10 / item1 item10 item2 / item1 item2 item10\n"
    );
}

#[test]
fn collator_case_first_upper_puts_uppercase_first() {
    let source = r#"
        var letters = ["a", "A", "b", "B"];
        print(sorted(letters, new Intl.Collator("en", { caseFirst: "upper" }).compare), "/", sorted(letters, new Intl.Collator("en", { caseFirst: "lower" }).compare), "/", sorted(letters, new Intl.Collator("en-u-kf-upper").compare), "/", sorted(letters, new Intl.Collator("en").compare));
    "#;
    assert_eq!(printed(source), "A a B b / a A b B / A a B b / a A b B\n");
}

#[test]
fn collator_ignore_punctuation_skips_punctuation() {
    let source = r#"
        print(new Intl.Collator("en", { ignorePunctuation: true }).compare("a-b", "ab"), new Intl.Collator("en").compare("a-b", "ab"));
        print(new Intl.Collator("en").resolvedOptions().ignorePunctuation, new Intl.Collator("th").resolvedOptions().ignorePunctuation);
    "#;
    assert_eq!(printed(source), "0 -1\nfalse true\n");
}

#[test]
fn collator_usage_search_resolves_the_search_collation() {
    // ICU4X's compiled data has no search collations: German search tells ä from a in Node
    // (-1), and compares as German sort does here.
    let source = r#"
        var options = new Intl.Collator("en", { usage: "search" }).resolvedOptions();
        print(options.usage, options.collation, options.sensitivity, options.locale);
        print(new Intl.Collator("de", { usage: "search", sensitivity: "base" }).compare("a", "ä"), new Intl.Collator("de", { usage: "sort", sensitivity: "base" }).compare("a", "ä"));
        print(new Intl.Collator("en-u-co-search").resolvedOptions().collation, new Intl.Collator("en", { collation: "search" }).resolvedOptions().collation);
    "#;
    assert_eq!(
        printed(source),
        "search default variant en\n0 0\ndefault default\n"
    );
}

#[test]
fn collator_compare_is_a_bound_function_returning_minus_one_zero_or_one() {
    let source = r#"
        var collator = new Intl.Collator("en"), compare = collator.compare;
        print(typeof compare, compare.length, compare.name === "", compare("b", "a"), compare("a", "a"), compare("a", "b"));
        print(compare === collator.compare, compare === new Intl.Collator("en").compare, compare.call(null, "x", "y"));
        show(function () { return Object.getOwnPropertyDescriptor(Intl.Collator.prototype, "compare").get.call({}); });
    "#;
    assert_eq!(
        printed(source),
        "function 2 true 1 0 -1\ntrue false -1\nTypeError\n"
    );
}

#[test]
fn locale_compare_without_arguments_uses_the_default_locale() {
    let source = r#"print("ä".localeCompare("z"), "a".localeCompare("b"), "b".localeCompare("a"), "a".localeCompare("a"));"#;
    assert_eq!(printed_in("sv", source), "1 -1 1 0\n");
    assert_eq!(printed_in("de", source), "-1 -1 1 0\n");
    let source = r#"
        print("ä".localeCompare("z", "sv"), "ä".localeCompare("z", "de"), "a".localeCompare("A", "en", { sensitivity: "base" }));
        show(function () { return "a".localeCompare("b", "x-bad"); });
    "#;
    assert_eq!(printed_in("de", source), "1 -1 0\nRangeError\n");
}

#[test]
fn to_locale_upper_case_in_turkish_dots_the_capital_i() {
    let source = r#"
        print("istanbul".toLocaleUpperCase("tr"), "ISTANBUL".toLocaleLowerCase("tr"), "Iı".toLocaleLowerCase("az"), "istanbul".toLocaleUpperCase("en"), "İ".toLocaleLowerCase("tr").length);
        print("istanbul".toLocaleUpperCase(["tr-TR", "en"]), "istanbul".toLocaleUpperCase("tr-u-co-search"), "istanbul".toLocaleUpperCase(5));
        show(function () { return "a".toLocaleUpperCase("x-bad"); });
    "#;
    assert_eq!(
        printed(source),
        "İSTANBUL ıstanbul ıı ISTANBUL 1\nİSTANBUL İSTANBUL ISTANBUL\nRangeError\n"
    );
    assert_eq!(
        printed_in("tr", r#"print("i".toLocaleUpperCase());"#),
        "İ\n"
    );
}

#[test]
fn to_locale_lower_case_in_lithuanian_keeps_the_dot_above() {
    let source = r#"
        print(escape("Ì".toLocaleLowerCase("lt")), escape("i̇".toLocaleUpperCase("lt")), escape("Ì".toLocaleLowerCase("lt")), escape("Ì".toLocaleLowerCase("en")));
    "#;
    assert_eq!(printed(source), "i%u0307%u0300 I i%u0307%u0300 %EC\n");
}

#[test]
fn locale_case_mapping_without_a_tailoring_equals_the_plain_mapping() {
    // Every code point but the surrogates, a space after each, in both cases: a language
    // without case rules of its own maps as toUpperCase and toLowerCase do.
    let mut host = Host::new();
    let make = "var list = []; for (var c = 0; c <= 0x10ffff; c++) if (c < 0xd800 || c > 0xdfff) list.push(String.fromCodePoint(c)); var text = list.join(' ') + ' ';";
    host.run("setup.js", make).unwrap();
    for (method, plain) in [
        ("toLocaleUpperCase", "toUpperCase"),
        ("toLocaleLowerCase", "toLowerCase"),
    ] {
        for locale in ["\"en\"", "\"zh-CN\"", ""] {
            let same = format!("print(text.{method}({locale}) === text.{plain}())");
            host.run("test.js", &same).unwrap();
            assert_eq!(host.take_output(), "true\n", "{method}({locale})");
        }
    }
}

#[test]
fn segmenter_splits_grapheme_clusters_of_emoji_and_combining_marks() {
    let source = r#"
        var g = new Intl.Segmenter("en", { granularity: "grapheme" });
        print(segs(g.segment("é👨‍👩‍👧🇫🇷a")[Symbol.iterator]()), new Intl.Segmenter().segment("ab").containing(0).isWordLike);
    "#;
    assert_eq!(printed(source), "e\u{301}@0|👨‍👩‍👧@2|🇫🇷@10|a@14 undefined\n");
}

#[test]
fn segmenter_word_granularity_marks_word_like_segments() {
    let source = r#"
        var w = new Intl.Segmenter("en", { granularity: "word" });
        print(segs(w.segment("Hello, world! It's 3.5 apples.")[Symbol.iterator]()));
    "#;
    assert_eq!(
        printed(source),
        "Hello*@0|,@5| @6|world*@7|!@12| @13|It's*@14| @18|3.5*@19| @22|apples*@23|.@29\n"
    );
}

#[test]
fn segmenter_word_granularity_splits_chinese_text_into_words() {
    let source = r#"
        var z = new Intl.Segmenter("zh-CN", { granularity: "word" });
        print(segs(z.segment("我喜欢吃苹果")[Symbol.iterator]()));
    "#;
    assert_eq!(printed(source), "我*@0|喜欢*@1|吃*@3|苹果*@4\n");
}

#[test]
fn segmenter_sentence_granularity_splits_at_terminators() {
    let source = r#"
        var s = new Intl.Segmenter("en", { granularity: "sentence" });
        print(segs(s.segment("Hi there. How are you? Fine!")[Symbol.iterator]()));
    "#;
    assert_eq!(printed(source), "Hi there. @0|How are you? @10|Fine!@23\n");
}

#[test]
fn segments_containing_returns_the_segment_at_an_index_or_undefined() {
    let source = r#"
        var segments = new Intl.Segmenter("en", { granularity: "word" }).segment("Hello world");
        var c = segments.containing(7);
        print(c.segment, c.index, c.input, c.isWordLike, keys(c));
        print(JSON.stringify(segments.containing(5).segment), String(segments.containing(-1)), String(segments.containing(11)), segments.containing().segment, segments.containing("6.9").segment, segments.containing(5).isWordLike);
    "#;
    assert_eq!(
        printed(source),
        "world 6 Hello world true segment=world,index=6,input=Hello world,isWordLike=true\n\
         \" \" undefined undefined Hello world false\n"
    );
}

#[test]
fn segments_iterator_is_restartable_and_independent() {
    let source = r#"
        var segments = new Intl.Segmenter("en", { granularity: "word" }).segment("Hello world");
        var it1 = segments[Symbol.iterator](), it2 = segments[Symbol.iterator]();
        it1.next();
        print(JSON.stringify(it1.next().value.segment), it2.next().value.segment, it1 !== it2);
        print(segs(segments[Symbol.iterator]()), "/", segs(it1));
        print(Object.prototype.toString.call(segments), Object.prototype.toString.call(it1));
        var done = it2; segs(done); print(JSON.stringify(done.next()));
    "#;
    assert_eq!(
        printed(source),
        "\" \" Hello true\n\
         Hello*@0| @5|world*@6 / world*@6\n\
         [object Object] [object Segmenter String Iterator]\n\
         {\"done\":true}\n"
    );
}

#[test]
fn resolved_options_of_collator_and_segmenter_report_their_options() {
    let source = r#"
        print(keys(new Intl.Collator("en").resolvedOptions()));
        print(keys(new Intl.Collator("de-u-co-phonebk-kn-kf-upper", { sensitivity: "accent", ignorePunctuation: true }).resolvedOptions()));
        print(keys(new Intl.Collator("en", { usage: "search", numeric: true, caseFirst: "lower" }).resolvedOptions()));
        print(keys(new Intl.Collator("de", { collation: "phonebk" }).resolvedOptions()));
        print(new Intl.Collator("en-u-co-phonebk").resolvedOptions().locale, new Intl.Collator("en-u-co-phonebk").resolvedOptions().collation);
        print(keys(new Intl.Segmenter("en").resolvedOptions()), "/", keys(new Intl.Segmenter("fr", { granularity: "word" }).resolvedOptions()));
        print(Intl.Collator("en").resolvedOptions().locale, Intl.Collator.supportedLocalesOf(["sv", "xx"]).join(), Intl.Segmenter.supportedLocalesOf("zh-CN").join());
        show(function () { return new Intl.Collator("en", { sensitivity: "x" }); });
        show(function () { return new Intl.Collator("en", { usage: "x" }); });
        show(function () { return new Intl.Collator("en", { caseFirst: "x" }); });
        show(function () { return new Intl.Collator("en", { collation: "a-b" }); });
        show(function () { return new Intl.Segmenter("en", { granularity: "line" }); });
        show(function () { return Intl.Segmenter("en"); });
    "#;
    assert_eq!(
        printed(source),
        "locale=en,usage=sort,sensitivity=variant,ignorePunctuation=false,collation=default,numeric=false,caseFirst=false\n\
         locale=de-u-co-phonebk-kf-upper-kn,usage=sort,sensitivity=accent,ignorePunctuation=true,collation=phonebk,numeric=true,caseFirst=upper\n\
         locale=en,usage=search,sensitivity=variant,ignorePunctuation=false,collation=default,numeric=true,caseFirst=lower\n\
         locale=de,usage=sort,sensitivity=variant,ignorePunctuation=false,collation=phonebk,numeric=false,caseFirst=false\n\
         en default\n\
         locale=en,granularity=grapheme / locale=fr,granularity=word\n\
         en sv zh-CN\n\
         RangeError\nRangeError\nRangeError\nRangeError\nRangeError\nTypeError\n"
    );
}

#[test]
fn collating_case_mapping_and_segmenting_stop_a_long_input_on_a_small_budget() {
    // Each reads its input a unit of fuel per 64 code units: 4 Mi code units run out.
    for work in [
        "new Intl.Collator('en').compare(long, long + 'b');",
        "long.localeCompare(long + 'b');",
        "long.toLocaleUpperCase('tr');",
        "long.toLocaleLowerCase('lt');",
        "new Intl.Segmenter('en', { granularity: 'word' }).segment(long).containing(0);",
        "new Intl.Segmenter('en').segment(long)[Symbol.iterator]().next();",
    ] {
        let mut host = Host::new();
        host.run(
            "setup.js",
            "var long = 'a'; for (var i = 0; i < 22; i++) long += long;",
        )
        .unwrap();
        host.rt.refuel(10_000);
        let thrown = host.run("work.js", work).unwrap_err();
        assert_eq!(
            thrown.terminated,
            Some(luna_js::limits::Terminated::Fuel),
            "{work}"
        );
    }
}
