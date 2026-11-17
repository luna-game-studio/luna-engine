//! `Intl.ListFormat`, `Intl.DisplayNames`, `Intl.RelativeTimeFormat` and
//! `Intl.DurationFormat`. The expected output of a script is what Node 24 prints for it, where
//! its locale data and ICU4X's agree and it follows ECMA-402; the comment beside a line says
//! where they do not.

#![cfg(feature = "intl")]

use luna_js::testing::Host;

/// What `source` prints, after `show(f)`, which prints what `f` returns or the kind of what
/// it throws, `parts(list)`, which prints parts as `type:value`, with `/unit` where a part has
/// one, and `keys(o)`.
fn printed(source: &str) -> String {
    let prelude = r#"
        function show(f) { try { print(String(f())); } catch (e) { print(e.constructor.name); } }
        function parts(list) { var out = []; for (var i = 0; i < list.length; i++) out.push(list[i].type + ":" + list[i].value + (list[i].unit ? "/" + list[i].unit : "")); return out.join("|"); }
        function keys(o) { var out = []; for (var k in o) out.push(k + "=" + o[k]); return out.join(","); }
        function lf(l, o) { return new Intl.ListFormat(l, o); }
        function dn(l, o) { return new Intl.DisplayNames(l, o); }
        function rtf(l, o) { return new Intl.RelativeTimeFormat(l, o); }
        function df(l, o) { return new Intl.DurationFormat(l, o); }
        var L = ["a", "b", "c"];
    "#;
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", &format!("{prelude}{source}")) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn list_format_joins_conjunction_disjunction_and_unit_lists_per_locale() {
    let source = r#"
        print(lf("en").format(L), "|", lf("en", { type: "disjunction" }).format(L), "|", lf("en", { type: "unit" }).format(L), "|", lf("es").format(["x", "y", "i"]), "|", lf("es").format(["x", "hielo"]), "|", lf("es", { type: "disjunction" }).format(["x", "o"]));
        print(lf("zh-CN").format(L), "|", lf("zh-CN", { type: "disjunction" }).format(L), "|", lf("en").format([]), "|", lf("en").format(["one"]), "|", lf("en").format(["a", "b"]), "|", lf("en").format());
    "#;
    assert_eq!(
        printed(source),
        "a, b, and c | a, b, or c | a, b, c | x, y e i | x y hielo | x u o\n\
         a、b和c | a、b或c |  | one | a and b | \n"
    );
}

#[test]
fn list_format_styles_long_short_and_narrow_differ_where_the_locale_has_them() {
    let source = r#"
        var st = ["long", "short", "narrow"];
        for (var i = 0; i < 3; i++) print(st[i], lf("en", { style: st[i] }).format(L), "|", lf("en", { type: "unit", style: st[i] }).format(L), "|", lf("en", { type: "disjunction", style: st[i] }).format(L));
    "#;
    assert_eq!(
        printed(source),
        "long a, b, and c | a, b, c | a, b, or c\n\
         short a, b, & c | a, b, c | a, b, or c\n\
         narrow a, b, c | a b c | a, b, or c\n"
    );
}

#[test]
fn list_format_to_parts_labels_elements_and_literals() {
    let source = r#"
        print(parts(lf("en").formatToParts(["x", "y", "z"])));
        print(parts(lf("zh-CN", { type: "disjunction" }).formatToParts(["甲", "乙"])), lf("en").formatToParts([]).length);
    "#;
    assert_eq!(
        printed(source),
        "element:x|literal:, |element:y|literal:, and |element:z\n\
         element:甲|literal:或|element:乙 0\n"
    );
}

#[test]
fn list_format_rejects_an_iterable_holding_a_non_string() {
    // Until luna-js iterates arrays and strings by Symbol.iterator, ListFormat walks them
    // itself, and takes any other object only through its Symbol.iterator.
    let source = r#"
        show(function () { return lf("en").format(["a", 1]); });
        show(function () { return lf("en").format("abc"); });
        show(function () { return lf("en").format(null); });
        show(function () { return lf("en").format({ length: 1, 0: "a" }); });
        var closed = false, it = { next: function () { return { done: false, value: 2 }; }, "return": function () { closed = true; return {}; } };
        var iterable = {}; iterable[Symbol.iterator] = function () { return it; };
        show(function () { return lf("en").format(iterable); });
        print(closed);
        var n = 0, words = {}; words[Symbol.iterator] = function () { return { next: function () { n++; return n < 3 ? { done: false, value: "w" + n } : { done: true }; } }; };
        show(function () { return lf("en").format(words); });
        show(function () { return lf("en", { type: "x" }); });
        show(function () { return Intl.ListFormat("en"); });
    "#;
    assert_eq!(
        printed(source),
        "TypeError\na, b, and c\nTypeError\nTypeError\nTypeError\ntrue\nw1 and w2\nRangeError\nTypeError\n"
    );
}

#[test]
fn display_names_name_languages_regions_scripts_and_currencies() {
    // A code is canonicalized before its name is looked up: Node finds no name for "gb".
    // ICU4X 2.4's English names "zh-Hant" "Traditional Mandarin Chinese", where Node has
    // "Traditional Chinese".
    let source = r#"
        print(dn("en", { type: "language" }).of("fr"), "|", dn("en", { type: "language" }).of("zh-Hant"), "|", dn("en", { type: "region" }).of("JP"), "|", dn("en", { type: "region" }).of("419"), "|", dn("en", { type: "script" }).of("Cyrl"));
        print(dn("en", { type: "currency" }).of("EUR"), "|", dn("zh-CN", { type: "language" }).of("en-US"), "|", dn("de", { type: "region" }).of("US"), "|", dn("en", { type: "currency" }).of("jpy"), "|", dn("en", { type: "region" }).of("gb"));
    "#;
    assert_eq!(
        printed(source),
        "French | Traditional Mandarin Chinese | Japan | Latin America | Cyrillic\n\
         Euro | 美国英语 | Vereinigte Staaten | Japanese Yen | United Kingdom\n"
    );
}

#[test]
fn display_names_calendar_and_date_time_field_types_name_their_codes() {
    // ICU4X 2.4's data has no names of calendars or of date fields: each falls back to its
    // canonical code ("Gregorian Calendar", "era" and "week" in Node), or to undefined.
    let source = r#"
        print(dn("en", { type: "calendar" }).of("gregory"), "|", dn("en", { type: "calendar" }).of("ISLAMIC-civil"), "|", dn("en", { type: "dateTimeField" }).of("era"), "|", dn("en", { type: "dateTimeField" }).of("weekOfYear"), "|", String(dn("en", { type: "calendar", fallback: "none" }).of("gregory")));
        show(function () { return dn("en", { type: "dateTimeField" }).of("week"); });
        show(function () { return dn("en", { type: "calendar" }).of("x"); });
        show(function () { return dn("en", { type: "calendar" }).of("gregory_x"); });
    "#;
    assert_eq!(
        printed(source),
        "gregory | islamic-civil | era | weekOfYear | undefined\nRangeError\nRangeError\nRangeError\n"
    );
}

#[test]
fn display_names_language_display_dialect_and_standard_differ() {
    let source = r#"
        print(dn("en-GB", { type: "language", languageDisplay: "dialect" }).of("en-US"), "|", dn("en-GB", { type: "language", languageDisplay: "standard" }).of("en-US"), "|", dn("en", { type: "language" }).of("en-GB"), "|", dn("en", { type: "language", languageDisplay: "standard" }).of("nl-BE"), "|", dn("en", { type: "language" }).of("nl-BE"));
    "#;
    assert_eq!(
        printed(source),
        "American English | English (United States) | British English | Dutch (Belgium) | Flemish\n"
    );
}

#[test]
fn display_names_fallback_none_returns_undefined_for_an_unknown_code() {
    // ECMA-402's fallback is the canonical code: an upper-case region and currency, a
    // title-case script, where Node gives back the code as written ("xq", "xyz", "qaaa").
    let source = r#"
        print(String(dn("en", { type: "language", fallback: "none" }).of("xyz")), dn("en", { type: "language" }).of("xyz"), String(dn("en", { type: "region", fallback: "none" }).of("XQ")), dn("en", { type: "region" }).of("xq"), dn("en", { type: "currency" }).of("xyz"), dn("en", { type: "script" }).of("qaaa"));
    "#;
    assert_eq!(printed(source), "undefined xyz undefined XQ XYZ Qaaa\n");
}

#[test]
fn display_names_name_the_currencies_supported_values_of_lists() {
    // A former currency, the Andorran peseta, has a name in CLDR but is not listed: Node
    // names it.
    let source = r#"
        var names = dn("en", { type: "currency", fallback: "none" }), listed = Intl.supportedValuesOf("currency"), named = 0;
        for (var i = 0; i < listed.length; i++) if (typeof names.of(listed[i]) === "string") named++;
        print(named === listed.length, String(names.of("ADP")), dn("en", { type: "currency" }).of("ADP"), names.of("EUR"));
    "#;
    assert_eq!(printed(source), "true undefined ADP Euro\n");
}

#[test]
fn display_names_take_languages_of_five_to_eight_letters() {
    let source = r#"
        var names = dn("en", { type: "language" }), none = dn("en", { type: "language", fallback: "none" });
        print(names.of("abcde"), "|", names.of("ABCDEFGH"), "|", names.of("abcde-US"), "|", names.of("abcde-Latn-us"), "|", none.of("abcde"), "|", none.of("abcde-US"), "|", none.of("qaa-US"), "|", names.of("qaa-US"));
        show(function () { return names.of("abcdefghi"); });
        show(function () { return names.of("abcd"); });
    "#;
    assert_eq!(
        printed(source),
        "abcde | abcdefgh | abcde (United States) | abcde (Latin, United States) | undefined | undefined | undefined | qaa (United States)\nRangeError\nRangeError\n"
    );
}

#[test]
fn display_names_reject_an_ill_formed_code_with_a_range_error() {
    let source = r#"
        var bad = [["language", "en-u-ca-gregory"], ["language", "root"], ["language", "en_US"], ["region", "A"], ["region", "1234"], ["script", "Lat"], ["currency", "EU"], ["currency", "EUR1"]];
        for (var i = 0; i < bad.length; i++) show(function () { return dn("en", { type: bad[i][0] }).of(bad[i][1]); });
        show(function () { return dn("en"); });
        show(function () { return dn("en", { type: "language" }).of(); });
        show(function () { return dn("en", { type: "unit" }); });
    "#;
    assert_eq!(
        printed(source),
        format!(
            "{}TypeError\nRangeError\nRangeError\n",
            "RangeError\n".repeat(8)
        )
    );
}

#[test]
fn relative_time_format_formats_past_and_future_per_unit() {
    let source = r#"
        var units = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"];
        for (var i = 0; i < units.length; i++) print(units[i], rtf("en").format(-3, units[i]), "|", rtf("en").format(2, units[i] + "s"), "|", rtf("de").format(-1, units[i]), "|", rtf("zh-CN").format(5, units[i]), "|", rtf("en", { style: "short" }).format(-3, units[i]), "|", rtf("en", { style: "narrow" }).format(3, units[i]));
        print(rtf("en").format(-0, "day"), "|", rtf("en").format(0, "day"), "|", rtf("en").format(1.5, "hour"), "|", rtf("en").format(-1234567.891, "second"), "|", rtf("en", { numberingSystem: "arab" }).format(3, "day"));
        show(function () { return rtf("en").format(1, "decade"); });
        show(function () { return rtf("en").format(NaN, "day"); });
        show(function () { return rtf("en").format(Infinity, "day"); });
        show(function () { return rtf("en", { style: "x" }); });
        show(function () { return Intl.RelativeTimeFormat("en"); });
    "#;
    assert_eq!(
        printed(source),
        "second 3 seconds ago | in 2 seconds | vor 1 Sekunde | 5秒钟后 | 3 sec. ago | in 3s\n\
         minute 3 minutes ago | in 2 minutes | vor 1 Minute | 5分钟后 | 3 min. ago | in 3m\n\
         hour 3 hours ago | in 2 hours | vor 1 Stunde | 5小时后 | 3 hr. ago | in 3h\n\
         day 3 days ago | in 2 days | vor 1 Tag | 5天后 | 3 days ago | in 3d\n\
         week 3 weeks ago | in 2 weeks | vor 1 Woche | 5周后 | 3 wk. ago | in 3w\n\
         month 3 months ago | in 2 months | vor 1 Monat | 5个月后 | 3 mo. ago | in 3mo\n\
         quarter 3 quarters ago | in 2 quarters | vor 1 Quartal | 5个季度后 | 3 qtrs. ago | in 3q\n\
         year 3 years ago | in 2 years | vor 1 Jahr | 5年后 | 3 yr. ago | in 3y\n\
         0 days ago | in 0 days | in 1.5 hours | 1,234,567.891 seconds ago | in ٣ days\n\
         RangeError\nRangeError\nRangeError\nRangeError\nTypeError\n"
    );
}

#[test]
fn relative_time_format_numeric_auto_says_yesterday_and_tomorrow() {
    let source = r#"
        var auto = rtf("en", { numeric: "auto" });
        print(auto.format(-1, "day"), "|", auto.format(1, "day"), "|", auto.format(0, "day"), "|", auto.format(-0, "day"), "|", auto.format(-1, "year"), "|", auto.format(0, "second"), "|", auto.format(2, "day"), "|", rtf("de", { numeric: "auto" }).format(-2, "day"), "|", auto.format(1, "quarters"));
    "#;
    assert_eq!(
        printed(source),
        "yesterday | tomorrow | today | today | last year | now | in 2 days | vorgestern | next quarter\n"
    );
}

#[test]
fn relative_time_format_reads_no_option_inherited_from_object_prototype() {
    // Its NumberFormat's options are an object without a prototype.
    let source = r#"
        var names = ["localeMatcher", "numberingSystem", "style", "numeric", "minimumIntegerDigits", "useGrouping"];
        for (var i = 0; i < names.length; i++) Object.defineProperty(Object.prototype, names[i], { get: function () { throw new Error("read"); }, configurable: true });
        show(function () { return new Intl.RelativeTimeFormat("en").format(2, "day"); });
        for (var i = 0; i < names.length; i++) delete Object.prototype[names[i]];
    "#;
    assert_eq!(printed(source), "in 2 days\n");
}

#[test]
fn relative_time_format_takes_primitive_options_as_their_wrapper_objects() {
    let source = r#"
        show(function () { var o = rtf("en", true).resolvedOptions(); return o.style + " " + o.numeric; });
        show(function () { return rtf("en", 7).format(1, "day"); });
        Boolean.prototype.numeric = "auto";
        show(function () { return rtf("en", true).format(-1, "day"); });
        delete Boolean.prototype.numeric;
        show(function () { return rtf("en", null); });
    "#;
    assert_eq!(
        printed(source),
        "long always\nin 1 day\nyesterday\nTypeError\n"
    );
}

#[test]
fn display_names_reads_the_new_targets_prototype_before_its_options() {
    // Without options the constructor throws a TypeError for the missing type, after the read.
    let source = r#"
        var target = new Proxy(function () {}, { get: function (t, key) { if (key === "prototype") throw new SyntaxError(); return t[key]; } });
        show(function () { return Reflect.construct(Intl.DisplayNames, [], target); });
        show(function () { return new Intl.DisplayNames(); });
    "#;
    assert_eq!(printed(source), "SyntaxError\nTypeError\n");
}

#[test]
fn relative_time_format_to_parts_carries_the_numbers_unit() {
    let source = r#"
        print(parts(rtf("en").formatToParts(-1234.5, "day")));
        print(parts(rtf("en", { numeric: "auto" }).formatToParts(-1, "day")));
        print(parts(rtf("en").formatToParts(100, "years")));
    "#;
    assert_eq!(
        printed(source),
        "integer:1/day|group:,/day|integer:234/day|decimal:./day|fraction:5/day|literal: days ago\n\
         literal:yesterday\n\
         literal:in |integer:100/year|literal: years\n"
    );
}

#[test]
fn duration_format_long_short_narrow_and_digital_styles() {
    // ICU4X 2.4's narrow German writes an hour "1h" and joins the units as a list, where Node
    // writes "1 Std. 46 Min. 40 Sek.".
    let source = r#"
        var dur = { hours: 1, minutes: 46, seconds: 40 };
        var styles = ["long", "short", "narrow", "digital"];
        for (var i = 0; i < 4; i++) print(styles[i], df("en", { style: styles[i] }).format(dur), "|", df("en", { style: styles[i] }).format({ years: 2, days: 3, milliseconds: 5 }), "|", df("de", { style: styles[i] }).format(dur));
        print(df("en").format({ hours: -1, minutes: -2 }), "|", df("en", { style: "digital" }).format({ hours: -1, minutes: -2 }), "|", df("en").format({ hours: "2" }));
    "#;
    assert_eq!(
        printed(source),
        "long 1 hour, 46 minutes, 40 seconds | 2 years, 3 days, 5 milliseconds | 1 Stunde, 46 Minuten und 40 Sekunden\n\
         short 1 hr, 46 min, 40 sec | 2 yrs, 3 days, 5 ms | 1 Std., 46 Min. und 40 Sek.\n\
         narrow 1h 46m 40s | 2y 3d 5ms | 1h, 46 Min. und 40 Sek.\n\
         digital 1:46:40 | 2 yrs, 3 days, 0:00:00.005 | 1:46:40\n\
         -1 hr, 2 min | -1:02:00 | 2 hr\n"
    );
}

#[test]
fn duration_format_digital_style_pads_hours_minutes_and_seconds() {
    let source = r#"
        var digital = df("en", { style: "digital" });
        print(digital.format({ hours: 1, minutes: 2, seconds: 3 }), "|", digital.format({ minutes: 2 }), "|", digital.format({ hours: 10, seconds: 5 }), "|", df("en", { style: "digital", hoursDisplay: "always" }).format({ seconds: 5 }), "|", digital.format({ days: 1, hours: 2 }), "|", df("en", { hours: "2-digit", minutes: "numeric" }).format({ hours: 3, minutes: 4 }));
    "#;
    assert_eq!(
        printed(source),
        "1:02:03 | 0:02:00 | 10:00:05 | 0:00:05 | 1 day, 2:00:00 | 03:04:00\n"
    );
}

#[test]
fn duration_format_shows_seconds_that_only_a_fraction_makes_nonzero() {
    let source = r#"
        var o = { hours: "numeric", minutesDisplay: "auto", secondsDisplay: "auto" };
        print(df("en", o).format({ hours: 1, milliseconds: 1 }), "|", df("en", Object.assign({ fractionalDigits: 0 }, o)).format({ hours: 1, nanoseconds: 1 }), "|", df("en", o).format({ hours: 1 }));
    "#;
    assert_eq!(printed(source), "1:00:00.001 | 1:00:00 | 1\n");
}

#[test]
fn duration_format_fractional_digits_fold_subseconds_into_seconds() {
    let source = r#"
        print(df("en", { style: "digital", fractionalDigits: 3 }).format({ seconds: 1, milliseconds: 234, microseconds: 567 }), "|", df("en", { style: "digital" }).format({ seconds: 1, milliseconds: 234, microseconds: 567, nanoseconds: 891 }), "|", df("en", { fractionalDigits: 2 }).format({ seconds: 3, milliseconds: 456 }), "|", df("en", { style: "short", milliseconds: "numeric" }).format({ seconds: 3, milliseconds: 456 }), "|", df("en", { style: "digital", fractionalDigits: 0 }).format({ seconds: 1, milliseconds: 999 }));
        show(function () { return df("en", { fractionalDigits: 10 }); });
    "#;
    assert_eq!(
        printed(source),
        "0:00:01.234 | 0:00:01.234567891 | 3 sec, 456 ms | 3.456 sec | 0:00:01\nRangeError\n"
    );
}

#[test]
fn duration_format_carries_whole_seconds_out_of_fractional_units() {
    let source = r#"
        var digital = df("en", { style: "digital" });
        print(digital.format({ hours: 12, minutes: 34, seconds: 56, milliseconds: 1234567 }), "|", digital.format({ seconds: 1, microseconds: 2500000, nanoseconds: 1000000001 }), "|", df("en", { milliseconds: "numeric" }).format({ seconds: 1, milliseconds: 2500 }), "|", df("en").format({ seconds: 1, milliseconds: 2500 }));
    "#;
    assert_eq!(
        printed(source),
        "12:34:1290.567 | 0:00:04.500000001 | 3.5 sec | 1 sec, 2,500 ms\n"
    );
}

#[test]
fn duration_format_rejects_mixed_signs_and_non_integral_fields() {
    let source = r#"
        show(function () { return df("en").format({ hours: 1, minutes: -1 }); });
        show(function () { return df("en").format({ hours: 1.5 }); });
        show(function () { return df("en").format({}); });
        show(function () { return df("en").format({ hours: Infinity }); });
        show(function () { return df("en").format("PT1H"); });
        show(function () { return df("en").format(5); });
        show(function () { return df("en").format({ years: 4294967296 }); });
        show(function () { return df("en", { style: "digital", seconds: "long" }); });
        show(function () { return df("en", { millisecondsDisplay: "always", milliseconds: "numeric" }); });
        show(function () { return Intl.DurationFormat("en"); });
    "#;
    assert_eq!(
        printed(source),
        "RangeError\nRangeError\nTypeError\nRangeError\nRangeError\nTypeError\nRangeError\nRangeError\nRangeError\nTypeError\n"
    );
}

#[test]
fn duration_format_writes_numeric_units_without_grouping() {
    let source = r#"
        print(df("en", { style: "digital" }).format({ hours: 1234, minutes: 1234567, seconds: 12345678 }), "|", df("en", { hours: "numeric" }).format({ hours: 1234567, minutes: 20, seconds: 45 }), "|", df("en").format({ years: 1234, hours: 1234 }));
    "#;
    assert_eq!(
        printed(source),
        "1234:1234567:12345678 | 1234567:20:45 | 1,234 yrs, 1,234 hr\n"
    );
}

#[test]
fn duration_format_to_parts_labels_each_unit() {
    let source = r#"
        print(parts(df("en").formatToParts({ hours: 1, minutes: 46, seconds: 40 })));
        print(parts(df("en", { style: "digital" }).formatToParts({ hours: 1, minutes: 46, seconds: 40 })));
        print(parts(df("en").formatToParts({ years: 1234, seconds: 1, milliseconds: 500 })));
    "#;
    assert_eq!(
        printed(source),
        "integer:1/hour|literal: /hour|unit:hr/hour|literal:, |integer:46/minute|literal: /minute|unit:min/minute|literal:, |integer:40/second|literal: /second|unit:sec/second\n\
         integer:1/hour|literal::|integer:46/minute|literal::|integer:40/second\n\
         integer:1/year|group:,/year|integer:234/year|literal: /year|unit:yrs/year|literal:, |integer:1/second|literal: /second|unit:sec/second|literal:, |integer:500/millisecond|literal: /millisecond|unit:ms/millisecond\n"
    );
}

#[test]
fn duration_format_writes_fields_past_two_to_the_64_whole() {
    let source = r#"
        print(df("en", { style: "narrow" }).format({ nanoseconds: 1e20 }), "|", df("en").format({ nanoseconds: 1e20 }), "|", df("en", { style: "long" }).format({ hours: 1, microseconds: 3e19 }), "|", df("en", { style: "digital" }).format({ seconds: 1, nanoseconds: 1e20 }));
        print(parts(df("en").formatToParts({ hours: -1, nanoseconds: -1e20 })));
        print(parts(df("en").formatToParts({ nanoseconds: -1e20 })));
    "#;
    let big = "integer:100/nanosecond|group:,/nanosecond|integer:000/nanosecond|group:,/nanosecond|integer:000/nanosecond|group:,/nanosecond|integer:000/nanosecond|group:,/nanosecond|integer:000/nanosecond|group:,/nanosecond|integer:000/nanosecond|group:,/nanosecond|integer:000/nanosecond|literal: /nanosecond|unit:ns/nanosecond";
    assert_eq!(
        printed(source),
        format!(
            "100,000,000,000,000,000,000ns | 100,000,000,000,000,000,000 ns | 1 hour, 30,000,000,000,000,000,000 microseconds | 0:00:100000000001\n\
             minusSign:-/hour|integer:1/hour|literal: /hour|unit:hr/hour|literal:, |{big}\n\
             minusSign:-/nanosecond|{big}\n"
        )
    );
}

#[test]
fn duration_format_keeps_the_sign_of_what_a_fraction_carries() {
    let source = r#"
        var f = df("en", { milliseconds: "long", microseconds: "numeric" });
        print(f.format({ nanoseconds: -1e15 }), "|", f.format({ nanoseconds: -1e20 }), "|", f.format({ microseconds: -1e20 }), "|", f.format({ microseconds: -1500 }), "|", f.format({ milliseconds: -1, microseconds: -500 }));
        print(df("en", { seconds: "long", milliseconds: "numeric" }).format({ milliseconds: -2500 }), "|", df("en", { style: "digital" }).format({ milliseconds: -2500 }), "|", df("en", { seconds: "long", milliseconds: "numeric" }).format({ microseconds: -1e20 }));
        print(parts(f.formatToParts({ microseconds: -1500 })));
    "#;
    assert_eq!(
        printed(source),
        "-1,000,000,000 milliseconds | -100,000,000,000,000 milliseconds | -100,000,000,000,000,000 milliseconds | -1.5 milliseconds | -1.5 milliseconds\n\
         -2.5 seconds | -0:00:02.5 | -100,000,000,000,000 seconds\n\
         minusSign:-/millisecond|integer:1/millisecond|decimal:./millisecond|fraction:5/millisecond|literal: /millisecond|unit:milliseconds/millisecond\n"
    );
}

#[test]
fn resolved_options_of_each_constructor_report_their_options() {
    let source = r#"
        print(keys(lf("en-US").resolvedOptions()), "/", keys(lf("de", { type: "unit", style: "narrow" }).resolvedOptions()));
        print(keys(dn("en", { type: "language" }).resolvedOptions()), "/", keys(dn("en-u-nu-thai", { type: "region", style: "short", fallback: "none" }).resolvedOptions()), "/", keys(dn("en", { type: "currency" }).resolvedOptions()));
        print(keys(rtf("en").resolvedOptions()), "/", keys(rtf("ar-u-nu-arab", { numeric: "auto", style: "short" }).resolvedOptions()), "/", keys(rtf("en", { numberingSystem: "thai" }).resolvedOptions()));
        print(keys(df("en").resolvedOptions()));
        print(keys(df("fr", { style: "digital", fractionalDigits: 2, hoursDisplay: "always" }).resolvedOptions()));
    "#;
    assert_eq!(
        printed(source),
        "locale=en-US,type=conjunction,style=long / locale=de,type=unit,style=narrow\n\
         locale=en,style=long,type=language,fallback=code,languageDisplay=dialect / locale=en,style=short,type=region,fallback=none / locale=en,style=long,type=currency,fallback=code\n\
         locale=en,style=long,numeric=always,numberingSystem=latn / locale=ar-u-nu-arab,style=short,numeric=auto,numberingSystem=arab / locale=en,style=long,numeric=always,numberingSystem=thai\n\
         locale=en,numberingSystem=latn,style=short,years=short,yearsDisplay=auto,months=short,monthsDisplay=auto,weeks=short,weeksDisplay=auto,days=short,daysDisplay=auto,hours=short,hoursDisplay=auto,minutes=short,minutesDisplay=auto,seconds=short,secondsDisplay=auto,milliseconds=short,millisecondsDisplay=auto,microseconds=short,microsecondsDisplay=auto,nanoseconds=short,nanosecondsDisplay=auto\n\
         locale=fr,numberingSystem=latn,style=digital,years=short,yearsDisplay=auto,months=short,monthsDisplay=auto,weeks=short,weeksDisplay=auto,days=short,daysDisplay=auto,hours=numeric,hoursDisplay=always,minutes=2-digit,minutesDisplay=always,seconds=2-digit,secondsDisplay=always,milliseconds=numeric,millisecondsDisplay=auto,microseconds=numeric,microsecondsDisplay=auto,nanoseconds=numeric,nanosecondsDisplay=auto,fractionalDigits=2\n"
    );
}

#[test]
fn each_format_is_charged_for_the_parts_it_makes() {
    // A list of 100,000 elements, and a list of two strings of 4 Mi code units.
    for (setup, work) in [
        (
            "var f = new Intl.ListFormat('en'), list = []; for (var i = 0; i < 100000; i++) list.push('x');",
            "f.format(list);",
        ),
        (
            "var f = new Intl.ListFormat('en'), long = 'x'.repeat(1 << 22);",
            "f.format([long, long]);",
        ),
    ] {
        let mut host = Host::new();
        host.run("setup.js", setup).unwrap();
        host.rt.refuel(2_000);
        let thrown = host.run("work.js", work).unwrap_err();
        assert_eq!(
            thrown.terminated,
            Some(luna_js::limits::Terminated::Fuel),
            "{work}"
        );
    }
}

#[test]
fn an_end_of_the_run_inside_an_iterators_return_ends_list_format_too() {
    let mut host = Host::new();
    let setup = r#"
        var it = { next: function () { return { done: false, value: 2 }; }, "return": function () { for (;;) {} } };
        var iterable = {}; iterable[Symbol.iterator] = function () { return it; };
    "#;
    host.run("setup.js", setup).unwrap();
    host.rt.refuel(100_000);
    let work = "try { new Intl.ListFormat('en').format(iterable); } catch (e) {}";
    let thrown = host.run("work.js", work).unwrap_err();
    assert_eq!(thrown.terminated, Some(luna_js::limits::Terminated::Fuel));
}
