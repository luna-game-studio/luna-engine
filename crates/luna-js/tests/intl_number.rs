//! `Intl.NumberFormat`, `Intl.PluralRules`, and `toLocaleString` of `Number` and `BigInt`.
//! The expected output of a script is what Node 24 prints for it, where its locale data and
//! ICU4X's agree; the comment beside a line says where they do not.

#![cfg(feature = "intl")]

use luna_js::testing::Host;

/// What `source` prints, after `show(f)`, which prints what `f` returns or the kind of what
/// it throws, `parts(list)`, which prints formatted parts as `type:value/source`, and
/// `nf(locale, options)`.
fn printed(source: &str) -> String {
    let prelude = r#"
        function show(f) { try { print(String(f())); } catch (e) { print(e.constructor.name); } }
        function parts(list) { var out = []; for (var i = 0; i < list.length; i++) out.push(list[i].type + ":" + list[i].value + (list[i].source ? "/" + list[i].source : "")); return out.join("|"); }
        function nf(locale, options) { return new Intl.NumberFormat(locale, options); }
        function keys(o) { var out = []; for (var k in o) out.push(k + "=" + o[k]); return out.join(","); }
    "#;
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", &format!("{prelude}{source}")) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn number_format_groups_and_rounds_per_locale() {
    let source = r#"
        print(nf("en").format(1234567.891), nf("de").format(1234567.891), nf("zh-CN").format(1234567.891), nf("ar-EG").format(-1234.5), nf("en-IN").format(1234567.891), nf("fr").format(1234567.891));
        print(nf("en", { maximumFractionDigits: 0 }).format(2.5), nf("en", { minimumFractionDigits: 2 }).format(1), nf("en", { maximumSignificantDigits: 3 }).format(123456), nf("en", { minimumIntegerDigits: 4 }).format(5));
        print(nf("ar-u-nu-arab").format(1234.5), nf("en", { numberingSystem: "thai" }).format(1234.5), nf("en").format(-0), nf("en").format(1e21));
    "#;
    assert_eq!(
        printed(source),
        "1,234,567.891 1.234.567,891 1,234,567.891 \u{61c}-١٬٢٣٤٫٥ 12,34,567.891 1\u{202f}234\u{202f}567,891\n\
         3 1.00 123,000 0,005\n\
         ١٬٢٣٤٫٥ ๑,๒๓๔.๕ -0 1,000,000,000,000,000,000,000\n"
    );
}

#[test]
fn every_listed_numbering_system_writes_its_own_digits() {
    // ICU4X 2.4 has the digits of the numbering systems locales use by default alone.
    let source = r#"
        print(nf("en", { numberingSystem: "bali" }).format(1234.5), nf("en-u-nu-ahom", { notation: "scientific" }).format(-120));
        print(parts(nf("en", { numberingSystem: "bali", style: "percent" }).formatToParts(0.5)));
        var all = Intl.supportedValuesOf("numberingSystem"), latin = [];
        for (var i = 0; i < all.length; i++) if (/[0-9]/.test(nf("en", { numberingSystem: all[i] }).format(1234567890))) latin.push(all[i]);
        print(latin.join());
    "#;
    assert_eq!(
        printed(source),
        "\u{1b51},\u{1b52}\u{1b53}\u{1b54}.\u{1b55} -\u{11731}.\u{11732}E\u{11732}\n\
         integer:\u{1b55}\u{1b50}|percentSign:%\n\
         latn\n"
    );
}

#[test]
fn the_same_number_formats_alike_in_intl_and_luna_i18n() {
    // A message's number argument and Intl.NumberFormat's default options write a number
    // alike.
    for (language, number) in [("zh-CN", 12345.5), ("de", -9876543.21), ("hi", 1234567.0)] {
        let expected = luna_i18n::testing::number(language, &luna_i18n::Arg::Number(number));
        let source = format!("print(new Intl.NumberFormat('{language}').format({number}))");
        assert_eq!(printed(&source), format!("{expected}\n"), "{language}");
    }
}

#[test]
fn every_rounding_mode_rounds_the_halfway_cases_as_the_spec_lists() {
    let source = r#"
        var modes = ["ceil", "floor", "expand", "trunc", "halfCeil", "halfFloor", "halfExpand", "halfTrunc", "halfEven"];
        for (var i = 0; i < modes.length; i++) {
            var f = nf("en", { maximumFractionDigits: 0, roundingMode: modes[i] });
            print(modes[i], f.format(2.5), f.format(-2.5), f.format(1.5), f.format(-1.5), f.format(2.4), f.format(-2.6), f.format(0.5));
        }
        show(function () { return nf("en", { roundingMode: "bogus" }); });
    "#;
    assert_eq!(
        printed(source),
        "ceil 3 -2 2 -1 3 -2 1\nfloor 2 -3 1 -2 2 -3 0\nexpand 3 -3 2 -2 3 -3 1\ntrunc 2 -2 1 -1 2 -2 0\n\
         halfCeil 3 -2 2 -1 2 -3 1\nhalfFloor 2 -3 1 -2 2 -3 0\nhalfExpand 3 -3 2 -2 2 -3 1\n\
         halfTrunc 2 -2 1 -1 2 -3 0\nhalfEven 2 -2 2 -2 2 -3 0\nRangeError\n"
    );
}

#[test]
fn rounding_priority_chooses_between_significant_and_fraction_digits() {
    let source = r#"
        print(nf("en", { maximumFractionDigits: 2, maximumSignificantDigits: 2, roundingPriority: "morePrecision" }).format(1.234), nf("en", { maximumFractionDigits: 2, maximumSignificantDigits: 2, roundingPriority: "lessPrecision" }).format(1.234));
        print(nf("en", { maximumFractionDigits: 2, maximumSignificantDigits: 2, roundingPriority: "morePrecision" }).format(12345.678), nf("en", { maximumFractionDigits: 2, maximumSignificantDigits: 2, roundingPriority: "lessPrecision" }).format(12345.678), nf("en", { maximumFractionDigits: 2, maximumSignificantDigits: 2 }).format(1.234));
        show(function () { return nf("en", { roundingPriority: "x" }); });
        show(function () { return nf("en", { maximumFractionDigits: 2, maximumSignificantDigits: 2, roundingPriority: "auto" }).resolvedOptions().roundingPriority; });
    "#;
    assert_eq!(
        printed(source),
        "1.23 1.2\n12,345.68 12,000 1.2\nRangeError\nauto\n"
    );
}

#[test]
fn rounding_increment_is_accepted_only_with_fraction_digits_equal() {
    let source = r#"
        print(nf("en", { maximumFractionDigits: 2, minimumFractionDigits: 2, roundingIncrement: 5 }).format(1.234), nf("en", { maximumFractionDigits: 2, minimumFractionDigits: 2, roundingIncrement: 25 }).format(1.13), nf("en", { maximumFractionDigits: 0, roundingIncrement: 100 }).format(1234), nf("en", { minimumFractionDigits: 1, maximumFractionDigits: 1, roundingIncrement: 50 }).format(7.33), nf("en", { maximumFractionDigits: 0, roundingIncrement: 2500 }).format(3800));
        show(function () { return nf("en", { maximumFractionDigits: 2, minimumFractionDigits: 1, roundingIncrement: 5 }); });
        show(function () { return nf("en", { roundingIncrement: 3 }); });
        show(function () { return nf("en", { maximumSignificantDigits: 2, roundingIncrement: 5 }); });
        show(function () { return nf("en", { maximumFractionDigits: 2, minimumFractionDigits: 2, roundingIncrement: 5 }).resolvedOptions().roundingIncrement; });
    "#;
    assert_eq!(
        printed(source),
        "1.25 1.25 1,200 5.0 5,000\nRangeError\nRangeError\nTypeError\n5\n"
    );
}

#[test]
fn trailing_zero_display_strips_only_integer_results() {
    let source = r#"
        var f = nf("en", { minimumFractionDigits: 2, trailingZeroDisplay: "stripIfInteger" });
        print(f.format(5), f.format(5.1), f.format(5.004), nf("en", { minimumFractionDigits: 2, trailingZeroDisplay: "auto" }).format(5));
        show(function () { return nf("en", { trailingZeroDisplay: "x" }); });
    "#;
    assert_eq!(printed(source), "5 5.10 5.004 5.00\nRangeError\n");
}

#[test]
fn sign_display_covers_zero_negative_zero_and_nan() {
    let source = r#"
        var displays = ["auto", "always", "exceptZero", "negative", "never"];
        for (var i = 0; i < displays.length; i++) { var f = nf("en", { signDisplay: displays[i] }); print(displays[i], f.format(1), f.format(-1), f.format(0), f.format(-0), f.format(NaN), f.format(Infinity), f.format(-Infinity), f.format(-0.0001)); }
    "#;
    assert_eq!(
        printed(source),
        "auto 1 -1 0 -0 NaN ∞ -∞ -0\nalways +1 -1 +0 -0 +NaN +∞ -∞ -0\nexceptZero +1 -1 0 0 NaN +∞ -∞ 0\n\
         negative 1 -1 0 0 NaN ∞ -∞ 0\nnever 1 1 0 0 NaN ∞ ∞ 0\n"
    );
}

#[test]
fn use_grouping_accepts_min2_auto_always_and_false() {
    let source = r#"
        var g = ["min2", "auto", "always", false, true, "true", ""];
        for (var i = 0; i < g.length; i++) { var f = nf("es", { useGrouping: g[i] }); print(String(g[i]), f.format(1234), f.format(12345), f.resolvedOptions().useGrouping); }
        print(nf("en", { notation: "compact" }).resolvedOptions().useGrouping);
        show(function () { return nf("en", { useGrouping: "bogus" }); });
    "#;
    assert_eq!(
        printed(source),
        "min2 1234 12.345 min2\nauto 1234 12.345 auto\nalways 1.234 12.345 always\nfalse 1234 12345 false\n\
         true 1.234 12.345 always\ntrue 1234 12.345 auto\n 1234 12345 false\nmin2\nRangeError\n"
    );
}

#[test]
fn compact_notation_short_and_long_formats_thousands_and_millions() {
    let source = r#"
        var s = nf("en", { notation: "compact" }), l = nf("en", { notation: "compact", compactDisplay: "long" });
        print(s.format(1234), s.format(12345), s.format(1234567), s.format(999), l.format(1234), l.format(1234567), l.format(2500000000));
        var d = nf("de", { notation: "compact" }), z = nf("zh-CN", { notation: "compact" }), ja = nf("ja", { notation: "compact", compactDisplay: "long" });
        print(d.format(1234), d.format(1234567), z.format(12345), z.format(123456789), ja.format(12345));
    "#;
    assert_eq!(
        printed(source),
        "1.2K 12K 1.2M 999 1.2 thousand 1.2 million 2.5 billion\n1234 1,2\u{a0}Mio. 1.2万 1.2亿 1.2万\n"
    );
}

#[test]
fn a_currencys_digits_are_the_default_in_standard_notation_only() {
    let source = r#"
        var notations = ["standard", "compact", "engineering", "scientific"], currencies = ["JPY", "KWD", "USD"];
        for (var i = 0; i < notations.length; i++) {
            var line = [];
            for (var j = 0; j < currencies.length; j++) { var o = nf("en-US", { style: "currency", currency: currencies[j], notation: notations[i] }).resolvedOptions(); line.push(o.minimumFractionDigits + "-" + o.maximumFractionDigits); }
            print(notations[i], line.join(" "));
        }
    "#;
    assert_eq!(
        printed(source),
        "standard 0-0 3-3 2-2\ncompact 0-0 0-0 0-0\nengineering 0-3 0-3 0-3\nscientific 0-3 0-3 0-3\n"
    );
}

#[test]
fn scientific_and_engineering_notation_place_the_exponent() {
    let source = r#"
        var s = nf("en", { notation: "scientific" }), e = nf("en", { notation: "engineering" });
        print(s.format(123456), s.format(0.00012), s.format(-1.5), s.format(0), e.format(123456), e.format(0.00012), e.format(1234));
        print(parts(s.formatToParts(123456)));
        print(nf("de", { notation: "scientific", maximumFractionDigits: 1 }).format(123456));
    "#;
    assert_eq!(
        printed(source),
        "1.235E5 1.2E-4 -1.5E0 0E0 123.456E3 120E-6 1.234E3\n\
         integer:1|decimal:.|fraction:235|exponentSeparator:E|exponentInteger:5\n1,2E5\n"
    );
}

#[test]
fn currency_display_and_sign_accounting_format_negative_amounts() {
    let source = r#"
        var c = nf("en-US", { style: "currency", currency: "USD" });
        print(c.format(-1234.5), nf("en-US", { style: "currency", currency: "USD", currencySign: "accounting" }).format(-1234.5), nf("en-US", { style: "currency", currency: "EUR", currencyDisplay: "code" }).format(12), nf("en-US", { style: "currency", currency: "EUR", currencyDisplay: "name" }).format(12), nf("en-US", { style: "currency", currency: "EUR", currencyDisplay: "narrowSymbol" }).format(12));
        print(nf("de-DE", { style: "currency", currency: "EUR" }).format(-1234.5), nf("ja-JP", { style: "currency", currency: "JPY" }).format(1234.5), nf("zh-CN", { style: "currency", currency: "CNY" }).format(1234.5));
        show(function () { return nf("en", { style: "currency" }); });
        show(function () { return nf("en", { style: "currency", currency: "US" }); });
        print(nf("en", { style: "currency", currency: "usd" }).resolvedOptions().currency);
    "#;
    assert_eq!(
        printed(source),
        "-$1,234.50 ($1,234.50) EUR\u{a0}12.00 12.00 euros €12.00\n-1.234,50\u{a0}€ ￥1,235 ¥1,234.50\nTypeError\nRangeError\nUSD\n"
    );
}

#[test]
fn unit_style_formats_simple_and_compound_units() {
    let source = r#"
        print(nf("en", { style: "unit", unit: "kilometer" }).format(50), nf("en", { style: "unit", unit: "liter", unitDisplay: "long" }).format(16), nf("en", { style: "unit", unit: "liter", unitDisplay: "long" }).format(1), nf("en", { style: "unit", unit: "kilogram", unitDisplay: "narrow" }).format(5), nf("de", { style: "unit", unit: "hour", unitDisplay: "long" }).format(3));
        print(nf("en", { style: "unit", unit: "liter-per-kilometer" }).format(5), nf("en", { style: "percent" }).format(0.256), nf("de", { style: "percent" }).format(0.256));
        show(function () { return nf("en", { style: "unit" }); });
        show(function () { return nf("en", { style: "unit", unit: "furlong" }); });
        show(function () { return nf("en", { style: "unit", unit: "meter-per-furlong" }); });
    "#;
    assert_eq!(
        printed(source),
        "50 km 16 liters 1 liter 5kg 3 Stunden\n5 L/km 26% 26\u{a0}%\nTypeError\nRangeError\nRangeError\n"
    );
}

#[test]
fn a_unit_of_several_words_is_one_part() {
    let source = r#"
        function unit(u, d, l) { return nf(l || "en", { style: "unit", unit: u, unitDisplay: d }); }
        print(parts(unit("kilometer-per-hour", "long").formatToParts(2)));
        print(parts(unit("fluid-ounce", "long").formatToParts(-2)));
        print(parts(unit("meter-per-second", "long").formatToParts(1)));
        print(parts(unit("kilometer-per-hour", "long", "de").formatToParts(2)));
    "#;
    assert_eq!(
        printed(source),
        "integer:2|literal: |unit:kilometers per hour\n\
         minusSign:-|integer:2|literal: |unit:fluid ounces\n\
         integer:1|literal: |unit:meter per second\n\
         integer:2|literal: |unit:Kilometer pro Stunde\n"
    );
}

#[test]
fn a_per_pattern_may_write_the_denominator_before_the_number() {
    // Chinese's long per pattern is "每{1}{0}".
    let source = r#"
        var f = nf("zh-TW", { style: "unit", unit: "kilometer-per-hour", unitDisplay: "long" });
        print(f.format(-987));
        print(parts(f.formatToParts(-987)));
    "#;
    assert_eq!(
        printed(source),
        "每小時 -987 公里\nunit:每小時|literal: |minusSign:-|integer:987|literal: |unit:公里\n"
    );
}

#[test]
fn format_to_parts_labels_every_part() {
    let source = r#"
        print(parts(nf("en").formatToParts(-1234.5)));
        print(parts(nf("en-US", { style: "currency", currency: "USD" }).formatToParts(1234.5)));
        print(parts(nf("en", { style: "percent", signDisplay: "always" }).formatToParts(0.25)));
        print(parts(nf("en", { notation: "compact" }).formatToParts(12345)));
        print(parts(nf("en").formatToParts(NaN)), parts(nf("en").formatToParts(-Infinity)));
        print(parts(nf("en", { style: "unit", unit: "kilometer" }).formatToParts(50)));
    "#;
    assert_eq!(
        printed(source),
        "minusSign:-|integer:1|group:,|integer:234|decimal:.|fraction:5\n\
         currency:$|integer:1|group:,|integer:234|decimal:.|fraction:50\n\
         plusSign:+|integer:25|percentSign:%\ninteger:12|compact:K\nnan:NaN minusSign:-|infinity:∞\n\
         integer:50|literal: |unit:km\n"
    );
}

#[test]
fn format_range_collapses_equal_parts_and_marks_approximately_equal() {
    let source = r#"
        var f = nf("en-US", { style: "currency", currency: "USD", maximumFractionDigits: 0 });
        print(f.formatRange(3, 5), f.formatRange(2.9, 3.1), nf("en").formatRange(1, 1000), nf("en", { maximumFractionDigits: 0 }).formatRange(2.9, 3.1));
        print(parts(f.formatRangeToParts(3, 5)));
        print(parts(nf("en", { maximumFractionDigits: 0 }).formatRangeToParts(2.9, 3.1)));
        show(function () { return nf("en").formatRange(1); });
        show(function () { return nf("en").formatRange(NaN, 1); });
        print(nf("en").formatRange(5, 3));
    "#;
    assert_eq!(
        printed(source),
        "$3 – $5 ~$3 1–1,000 ~3\n\
         currency:$/startRange|integer:3/startRange|literal: – /shared|currency:$/endRange|integer:5/endRange\n\
         approximatelySign:~/shared|integer:3/shared\nTypeError\nRangeError\n5–3\n"
    );
}

#[test]
fn bigint_and_string_decimals_format_without_losing_digits() {
    let source = r#"
        print(nf("en").format(12345678901234567890n), nf("en", { maximumFractionDigits: 3 }).format("12345678901234567890.5"), nf("en").format("1e3"), nf("en").format(" 0x10 "), nf("en").format("-0"), nf("en").format("abc"), nf("en", { maximumFractionDigits: 20 }).format(0.1));
        print(nf("en").format(-12345678901234567890123n), nf("en", { notation: "compact" }).format(10n ** 15n), nf("en", { maximumFractionDigits: 20 }).format(0.30000000000000004));
    "#;
    // A Number is formatted from its exact value, as ECMA-402 says: Node writes 0.1 and
    // 0.30000000000000004 from their shortest digits.
    assert_eq!(
        printed(source),
        "12,345,678,901,234,567,890 12,345,678,901,234,567,890.5 1,000 16 -0 NaN 0.10000000000000000555\n\
         -12,345,678,901,234,567,890,123 1000T 0.30000000000000004441\n"
    );
}

#[test]
fn a_string_of_more_digits_than_a_decimal_keeps_rounds_as_its_value() {
    let source = r#"
        var zeros = "0".repeat(33000);
        print(nf("en").format("0." + "1".repeat(33000)), nf("en", { maximumFractionDigits: 2, roundingMode: "ceil" }).format("0.001" + zeros + "1"), nf("en", { maximumFractionDigits: 0, roundingMode: "halfEven" }).format("0.5" + zeros + "1"), nf("en", { maximumFractionDigits: 0, roundingMode: "halfEven" }).format("0.5" + zeros));
        print(nf("en").format("0x" + "f".repeat(20)), nf("en").format("0b" + "1".repeat(64)), nf("en").format("0o" + "7".repeat(30)));
    "#;
    assert_eq!(
        printed(source),
        "0.111 0.01 1 0\n\
         1,208,925,819,614,629,174,706,175 18,446,744,073,709,551,615 1,237,940,039,285,380,274,899,124,223\n"
    );
}

#[test]
fn scientific_notation_keeps_every_fraction_digit_of_a_long_string() {
    let source = r#"
        var tiny = "0." + "0".repeat(400) + "1234567".repeat(30);
        print(nf("en", { notation: "scientific", maximumFractionDigits: 100 }).format("1." + "2".repeat(200) + "5"));
        print(nf("en", { notation: "scientific", maximumFractionDigits: 60 }).format(tiny));
        print(nf("en", { notation: "compact", maximumFractionDigits: 100 }).format("12345." + "6".repeat(150)));
        print(nf("en", { notation: "engineering", maximumFractionDigits: 100 }).format("9".repeat(300)), nf("en", { notation: "engineering", maximumFractionDigits: 40 }).format("12345678".repeat(20)), nf("en", { notation: "scientific", maximumFractionDigits: 50 }).format("3".repeat(60) + ".5"));
    "#;
    assert_eq!(
        printed(source),
        "1.2222222222222222222222222222222222222222222222222222222222222222222222222222222222222222222222222222E0\n\
         1.234567123456712345671234567123456712345671234567123456712346E-401\n\
         12.3456666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666667K\n\
         1E300 1.2345678123456781234567812345678123456781E159 3.33333333333333333333333333333333333333333333333333E59\n"
    );
}

#[test]
fn nan_is_written_with_the_locales_symbol() {
    let source = r#"
        var tags = ["zh-TW", "ar", "fa", "ru", "de", "kk", "zh", "yue-Hans", "ja"], out = [];
        for (var i = 0; i < tags.length; i++) out.push(nf(tags[i]).format(NaN));
        print(out.join("|"));
        print(parts(nf("ru", { signDisplay: "always" }).formatToParts(NaN)));
    "#;
    assert_eq!(
        printed(source),
        "非數值|ليس رقمًا|ناعدد|не число|NaN|сан емес|NaN|非数值|NaN\nplusSign:+|nan:не число\n"
    );
}

#[test]
fn plural_rules_select_cardinal_and_ordinal_categories() {
    let source = r#"
        var c = new Intl.PluralRules("en"), o = new Intl.PluralRules("en", { type: "ordinal" });
        print(c.select(0), c.select(1), c.select(2), c.select(1.5), o.select(1), o.select(2), o.select(3), o.select(4), o.select(11), o.select(21), o.select(22), o.select(103));
        var ar = new Intl.PluralRules("ar");
        print(ar.select(0), ar.select(1), ar.select(2), ar.select(3), ar.select(11), ar.select(100));
        print(new Intl.PluralRules("en", { minimumFractionDigits: 1 }).select(1), new Intl.PluralRules("ru").select(21), new Intl.PluralRules("ru").select(25), new Intl.PluralRules("zh").select(1));
        show(function () { return Intl.PluralRules(); });
    "#;
    assert_eq!(
        printed(source),
        "other one other other one two few other other one two few\nzero one two few many other\nother one many other\nTypeError\n"
    );
}

#[test]
fn plural_rules_select_range_follows_the_locales_range_rules() {
    let source = r#"
        print(new Intl.PluralRules("en").selectRange(1, 2), new Intl.PluralRules("fr").selectRange(0, 1), new Intl.PluralRules("ru").selectRange(1, 2), new Intl.PluralRules("ru").selectRange(1, 5), new Intl.PluralRules("ar").selectRange(0, 1));
        show(function () { return new Intl.PluralRules("en").selectRange(1); });
        show(function () { return new Intl.PluralRules("en").selectRange(NaN, 1); });
    "#;
    assert_eq!(
        printed(source),
        "other one few many zero\nTypeError\nRangeError\n"
    );
}

#[test]
fn resolved_options_report_every_option_in_spec_order() {
    let source = r#"
        print(keys(nf("en").resolvedOptions()));
        print(keys(nf("de", { style: "currency", currency: "eur", maximumSignificantDigits: 3, notation: "compact", signDisplay: "always" }).resolvedOptions()));
        print(keys(nf("en", { style: "unit", unit: "meter", unitDisplay: "long", roundingPriority: "lessPrecision" }).resolvedOptions()));
        print(keys(nf("en", { notation: "compact" }).resolvedOptions()));
        print(keys(new Intl.PluralRules("en").resolvedOptions()));
        print(keys(new Intl.PluralRules("ar", { type: "ordinal" }).resolvedOptions()));
        print(new Intl.PluralRules("ar").resolvedOptions().pluralCategories.join());
    "#;
    assert_eq!(
        printed(source),
        "locale=en,numberingSystem=latn,style=decimal,minimumIntegerDigits=1,minimumFractionDigits=0,maximumFractionDigits=3,useGrouping=auto,notation=standard,signDisplay=auto,roundingIncrement=1,roundingMode=halfExpand,roundingPriority=auto,trailingZeroDisplay=auto\n\
         locale=de,numberingSystem=latn,style=currency,currency=EUR,currencyDisplay=symbol,currencySign=standard,minimumIntegerDigits=1,minimumSignificantDigits=1,maximumSignificantDigits=3,useGrouping=min2,notation=compact,compactDisplay=short,signDisplay=always,roundingIncrement=1,roundingMode=halfExpand,roundingPriority=auto,trailingZeroDisplay=auto\n\
         locale=en,numberingSystem=latn,style=unit,unit=meter,unitDisplay=long,minimumIntegerDigits=1,minimumFractionDigits=0,maximumFractionDigits=3,minimumSignificantDigits=1,maximumSignificantDigits=21,useGrouping=auto,notation=standard,signDisplay=auto,roundingIncrement=1,roundingMode=halfExpand,roundingPriority=lessPrecision,trailingZeroDisplay=auto\n\
         locale=en,numberingSystem=latn,style=decimal,minimumIntegerDigits=1,minimumFractionDigits=0,maximumFractionDigits=0,minimumSignificantDigits=1,maximumSignificantDigits=2,useGrouping=min2,notation=compact,compactDisplay=short,signDisplay=auto,roundingIncrement=1,roundingMode=halfExpand,roundingPriority=morePrecision,trailingZeroDisplay=auto\n\
         locale=en,type=cardinal,minimumIntegerDigits=1,minimumFractionDigits=0,maximumFractionDigits=3,pluralCategories=one,other,roundingIncrement=1,roundingMode=halfExpand,roundingPriority=auto,trailingZeroDisplay=auto\n\
         locale=ar,type=ordinal,minimumIntegerDigits=1,minimumFractionDigits=0,maximumFractionDigits=3,pluralCategories=other,roundingIncrement=1,roundingMode=halfExpand,roundingPriority=auto,trailingZeroDisplay=auto\n\
         zero,one,two,few,many,other\n"
    );
}

#[test]
fn number_and_bigint_to_locale_string_take_locales_and_options() {
    let source = r#"
        print((1234.5).toLocaleString(), (1234.5).toLocaleString("de"), (0.5).toLocaleString("en", { style: "percent" }), (1234n).toLocaleString("de"), (12345678901234567890n).toLocaleString("en"), (NaN).toLocaleString("de"));
        show(function () { return (1).toLocaleString("x-bad"); });
        show(function () { return (1).toLocaleString("en", { style: "bogus" }); });
        show(function () { return Number.prototype.toLocaleString.call("1"); });
    "#;
    assert_eq!(
        printed(source),
        "1,234.5 1.234,5 50% 1.234 12,345,678,901,234,567,890 NaN\nRangeError\nRangeError\nTypeError\n"
    );
}

#[test]
fn a_format_is_charged_for_the_digits_it_writes_beside_those_it_reads() {
    // Without grouping a format has one part however many digits it writes: reading the
    // string, formatting its digits and writing the result are each charged a unit per 64.
    let mut host = Host::new();
    host.run("setup.js", "var f = new Intl.NumberFormat('en', { useGrouping: false }); var long = '1'.repeat(1 << 14);").unwrap();
    let before = host.rt.fuel_used();
    host.run("work.js", "f.format(long);").unwrap();
    let used = host.rt.fuel_used() - before;
    assert!(used >= 3 * ((1 << 14) / 64 - 1), "{used} units");
}

#[test]
fn a_long_format_stops_on_a_small_budget() {
    // Formatting is charged per digit: a long decimal string runs out of fuel.
    let mut host = Host::new();
    host.run("setup.js", "var f = new Intl.NumberFormat('en', { maximumFractionDigits: 100 }); var long = '1'.repeat(30000) + '.5';").unwrap();
    host.rt.refuel(200);
    let thrown = host.run("work.js", "f.format(long);").unwrap_err();
    assert_eq!(thrown.terminated, Some(luna_js::limits::Terminated::Fuel));
}

#[test]
fn number_format_called_on_one_of_its_instances_chains_through_a_symbol() {
    // ECMA-402's legacy constructor: the new NumberFormat sits on the object under
    // %Intl%.[[FallbackSymbol]], which `format` and `resolvedOptions` unwrap; formatToParts
    // needs the slots themselves (official QuickJS unwraps there too).
    let source = r#"
        var o = Object.create(Intl.NumberFormat.prototype);
        var r = Intl.NumberFormat.call(o, "de");
        var symbols = Object.getOwnPropertySymbols(o), d = Object.getOwnPropertyDescriptor(o, symbols[0]);
        print(r === o, symbols.length, String(symbols[0]), d.writable, d.enumerable, d.configurable, d.value instanceof Intl.NumberFormat);
        print(Intl.NumberFormat.prototype.resolvedOptions.call(o).locale, Object.getOwnPropertyDescriptor(Intl.NumberFormat.prototype, "format").get.call(o)(1234.5));
        show(function () { return Intl.NumberFormat.prototype.formatToParts.call(o, 1); });
        show(function () { return Intl.NumberFormat.call({}, "de") instanceof Intl.NumberFormat; });
        show(function () { return new Intl.NumberFormat("de") === Intl.NumberFormat.call(Object.create(Intl.NumberFormat.prototype)); });
        var frozen = Object.preventExtensions(Object.create(Intl.NumberFormat.prototype));
        show(function () { return Intl.NumberFormat.call(frozen); });
    "#;
    assert_eq!(
        printed(source),
        "true 1 Symbol(IntlLegacyConstructedSymbol) false false false true\n\
         de 1.234,5\nTypeError\ntrue\nfalse\nTypeError\n"
    );
}

#[test]
fn the_unit_percent_short_and_narrow_take_the_locales_percent_pattern() {
    // ICU4X 2.4's unit data has no percent: its long name is the identifier in every locale,
    // where Node writes "-123 Prozent" in German. ICU4X's French percent pattern has a
    // no-break space where Node's has a narrow one (U+202F).
    let source = r#"
        var u = function (l, d) { return new Intl.NumberFormat(l, { style: "unit", unit: "percent", unitDisplay: d }); };
        print(u("en-US").format(-123), "|", u("en-US", "narrow").format(-123), "|", u("en-US", "long").format(-123), "|", JSON.stringify(u("de").format(-123)), "|", JSON.stringify(u("fr", "narrow").format(5)));
        var p = u("en-US").formatToParts(-123), out = [];
        for (var i = 0; i < p.length; i++) out.push(p[i].type + ":" + p[i].value);
        print(out.join("|"));
    "#;
    assert_eq!(
        printed(source),
        "-123% | -123% | -123 percent | \"-123\u{a0}%\" | \"5\u{a0}%\"\n\
         minusSign:-|integer:123|unit:%\n"
    );
}
