//! `Intl.DateTimeFormat` and the locale methods of `Date`. The expected output of a script
//! is what Node 24 prints for it, where its locale data and ICU4X's agree; the comment beside
//! a line says where they do not. The time is 2024-03-05T14:07:09.123Z unless a line says.
//! Node writes a plain space before "AM" and "PM" where CLDR, and so ICU4X, has U+202F.

#![cfg(feature = "intl")]

use luna_js::embed::Host as Embedder;
use luna_js::testing::Host;

/// An embedder with the clock `now` and the time zone `zone` for Intl.
struct Clock {
    now: Option<f64>,
    zone: &'static str,
}

impl Embedder for Clock {
    fn now_ms(&mut self) -> Option<f64> {
        self.now
    }

    fn time_zone_id(&mut self) -> String {
        self.zone.to_string()
    }
}

const PRELUDE: &str = r#"
    function show(f) { try { print(String(f())); } catch (e) { print(e.constructor.name); } }
    function parts(list) { var out = []; for (var i = 0; i < list.length; i++) out.push(list[i].type + ":" + list[i].value + (list[i].source ? "/" + list[i].source : "")); return out.join("|"); }
    function keys(o) { var out = []; for (var k in o) out.push(k + "=" + o[k]); return out.join(","); }
    function dtf(l, o) { return new Intl.DateTimeFormat(l, o); }
    function merged(base, more) { var o = {}, k; for (k in base) o[k] = base[k]; for (k in more) o[k] = more[k]; return o; }
    var d = new Date(Date.UTC(2024, 2, 5, 14, 7, 9, 123));
"#;

/// What `source` prints after the prelude, in a host with `embedder`'s answers.
fn printed_with(embedder: Clock, source: &str) -> String {
    let mut host = Host::new();
    host.rt.set_host(Box::new(embedder));
    if let Err(thrown) = host.run("test.js", &format!("{PRELUDE}{source}")) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// What `source` prints in a host with no clock, in UTC.
fn printed(source: &str) -> String {
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", &format!("{PRELUDE}{source}")) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn date_style_and_time_style_format_per_locale() {
    let source = r#"
        var ls = ["en-US", "de", "ja", "zh-CN"];
        for (var i = 0; i < ls.length; i++) print(ls[i], "|", dtf(ls[i], { dateStyle: "full", timeStyle: "long" }).format(d), "|", dtf(ls[i], { dateStyle: "short", timeStyle: "short" }).format(d), "|", dtf(ls[i], { dateStyle: "medium" }).format(d), "|", dtf(ls[i], { timeStyle: "medium" }).format(d));
    "#;
    assert_eq!(
        printed(source),
        "en-US | Tuesday, March 5, 2024 at 2:07:09\u{202f}PM UTC | 3/5/24, 2:07\u{202f}PM | Mar 5, 2024 | 2:07:09\u{202f}PM\n\
         de | Dienstag, 5. März 2024 um 14:07:09 UTC | 05.03.24, 14:07 | 05.03.2024 | 14:07:09\n\
         ja | 2024年3月5日火曜日 14:07:09 UTC | 2024/03/05 14:07 | 2024/03/05 | 14:07:09\n\
         zh-CN | 2024年3月5日星期二 UTC 14:07:09 | 2024/3/5 14:07 | 2024年3月5日 | 14:07:09\n"
    );
}

#[test]
fn component_options_map_to_the_nearest_available_pattern() {
    // ICU4X's field sets start a time at the hour and show a full year beside a month's
    // name: Node writes "Mar 24" and "07:09" for the second and fifth.
    let source = r#"
        print(dtf("en-US", { month: "long", day: "numeric" }).format(d), "|", dtf("en-US", { year: "2-digit", month: "short" }).format(d), "|", dtf("en-US", { weekday: "long", hour: "numeric" }).format(d));
        print(dtf("de", { month: "2-digit", day: "2-digit", year: "numeric" }).format(d), "|", dtf("en-US", { minute: "2-digit", second: "2-digit" }).format(d), "|", dtf("en-US").format(d), "|", dtf("en-US", { era: "short", year: "numeric" }).format(d));
    "#;
    assert_eq!(
        printed(source),
        "March 5 | Mar 2024 | Tuesday 2\u{202f}PM\n\
         05.03.2024 | 2:07:09\u{202f}PM | 3/5/2024 | 2024 AD\n"
    );
}

#[test]
fn date_style_with_a_component_option_throws_a_type_error() {
    let source = r#"
        show(function () { return dtf("en", { dateStyle: "short", year: "numeric" }); });
        show(function () { return dtf("en", { timeStyle: "short", hour: "numeric" }); });
        show(function () { return dtf("en", { dateStyle: "short", timeZoneName: "short" }); });
        show(function () { return dtf("en", { timeStyle: "short", fractionalSecondDigits: 2 }); });
        show(function () { return dtf("en", { dateStyle: "short", hour12: true, calendar: "gregory" }).resolvedOptions().dateStyle; });
        show(function () { return dtf("en", { dateStyle: "huge" }); });
    "#;
    assert_eq!(
        printed(source),
        "TypeError\nTypeError\nTypeError\nTypeError\nshort\nRangeError\n"
    );
}

#[test]
fn hour_cycle_and_hour12_resolve_as_the_spec_orders_them() {
    let source = r#"
        function hc(l, o) { var f = dtf(l, merged({ hour: "numeric", minute: "numeric" }, o)); var r = f.resolvedOptions(); return f.format(d) + " " + r.hourCycle + " " + r.hour12; }
        print(hc("en-US", {}), "/", hc("en-US", { hour12: false }), "/", hc("en-US", { hourCycle: "h23" }), "/", hc("en-US", { hourCycle: "h23", hour12: true }));
        print(hc("ja", { hour12: true }), "/", hc("de", {}), "/", hc("en-US-u-hc-h23", {}), "/", hc("en-US-u-hc-h23", { hour12: true }), "/", hc("ja-u-hc-h11", {}), "/", hc("en-US", { hourCycle: "h24" }));
        print(dtf("en-US", { year: "numeric" }).resolvedOptions().hourCycle, dtf("en-US-u-hc-h23", { hour: "numeric" }).resolvedOptions().locale, dtf("en-US-u-hc-h23", { hour: "numeric", hour12: true }).resolvedOptions().locale);
    "#;
    assert_eq!(
        printed(source),
        "2:07\u{202f}PM h12 true / 14:07 h23 false / 14:07 h23 false / 2:07\u{202f}PM h12 true\n\
         午後2:07 h12 true / 14:07 h23 false / 14:07 h23 false / 2:07\u{202f}PM h12 true / 午後2:07 h11 true / 14:07 h24 false\n\
         undefined en-US-u-hc-h23 en-US\n"
    );
}

#[test]
fn the_cycle_h24_writes_midnight_as_24() {
    // Node writes plain spaces around a range's dash, where CLDR has thin ones.
    let source = r#"
        var midnight = new Date(Date.UTC(2024, 2, 5, 0, 7, 9)), three = new Date(Date.UTC(2024, 2, 5, 3, 0, 0));
        var f = dtf("en", { hour: "numeric", minute: "numeric", hourCycle: "h24", timeZone: "UTC" });
        print(f.format(midnight), "|", dtf("en-u-hc-h24", { timeStyle: "short", timeZone: "UTC" }).format(midnight), "|", dtf("ar-u-nu-arab", { hour: "2-digit", minute: "2-digit", hourCycle: "h24", timeZone: "UTC" }).format(midnight), "|", f.format(three));
        print(parts(f.formatRangeToParts(midnight, three)));
    "#;
    assert_eq!(
        printed(source),
        "24:07 | 24:07 | \u{662}\u{664}:\u{660}\u{667} | 03:00\n\
         hour:24/startRange|literal::/startRange|minute:07/startRange|literal:\u{2009}–\u{2009}/shared|hour:03/endRange|literal::/endRange|minute:00/endRange\n"
    );
}

#[test]
fn resolved_options_report_the_era_asked_for() {
    // ICU4X writes an era at the width of the rest of the pattern: "AD" for all three.
    let source = r#"
        var eras = ["narrow", "short", "long"], out = [];
        for (var i = 0; i < 3; i++) out.push(dtf("en", { era: eras[i], year: "numeric" }).resolvedOptions().era);
        print(out.join());
    "#;
    assert_eq!(printed(source), "narrow,short,long\n");
}

#[test]
fn options_are_read_in_the_order_the_spec_lists_them() {
    let source = r#"
        var read = [], o = {}, names = ["weekday", "era", "year", "month", "day", "dayPeriod", "hour", "minute", "second", "fractionalSecondDigits", "timeZoneName", "hour12", "hourCycle", "timeZone", "calendar", "numberingSystem", "localeMatcher", "formatMatcher", "dateStyle", "timeStyle"];
        function reads(k) { Object.defineProperty(o, k, { get: function () { read.push(k); return undefined; } }); }
        for (var i = 0; i < names.length; i++) reads(names[i]);
        dtf("en", o);
        print(read.join(","));
    "#;
    assert_eq!(
        printed(source),
        "localeMatcher,calendar,numberingSystem,hour12,hourCycle,timeZone,weekday,era,year,month,day,dayPeriod,hour,minute,second,fractionalSecondDigits,timeZoneName,formatMatcher,dateStyle,timeStyle\n"
    );
}

#[test]
fn fractional_second_digits_show_one_to_three_digits() {
    // ICU4X's field sets show fractional seconds in a time from the hour: Node writes "9.1",
    // "07:09.123" and "12".
    let source = r#"
        print(dtf("en", { second: "numeric", fractionalSecondDigits: 1 }).format(d), "|", dtf("en", { minute: "numeric", second: "numeric", fractionalSecondDigits: 3 }).format(d), "|", dtf("en", { fractionalSecondDigits: 2 }).format(d));
        show(function () { return dtf("en", { fractionalSecondDigits: 4 }); });
        show(function () { return dtf("en", { fractionalSecondDigits: 0 }); });
    "#;
    assert_eq!(
        printed(source),
        "2:07:09.1\u{202f}PM | 2:07:09.123\u{202f}PM | 2:07:09.12\u{202f}PM\nRangeError\nRangeError\n"
    );
}

#[test]
fn day_period_formats_narrow_short_and_long() {
    // ICU4X 2.4's field sets have no flexible day periods: a 12-hour clock shows AM or PM,
    // where Node writes "9 at night" and "noon" ("n" narrow); Chinese hours are 24-hour.
    let source = r#"
        var evening = new Date(Date.UTC(2024, 2, 5, 21, 7)), noon = new Date(Date.UTC(2024, 2, 5, 12, 0));
        var ws = ["narrow", "short", "long"];
        for (var i = 0; i < 3; i++) print(ws[i], dtf("en-US", { hour: "numeric", dayPeriod: ws[i] }).format(evening), "|", dtf("en-US", { dayPeriod: ws[i] }).format(noon), "|", dtf("zh-CN", { hour: "numeric", dayPeriod: ws[i] }).format(evening));
    "#;
    assert_eq!(
        printed(source),
        "narrow 9\u{202f}PM | 12\u{202f}PM | 21时\nshort 9\u{202f}PM | 12\u{202f}PM | 21时\nlong 9\u{202f}PM | 12\u{202f}PM | 21时\n"
    );
}

#[test]
fn era_and_calendar_extension_use_the_requested_calendar() {
    let source = r#"
        print(dtf("ja-JP-u-ca-japanese", { era: "long", year: "numeric", month: "long", day: "numeric" }).format(d), "|", dtf("th-TH-u-ca-buddhist", { year: "numeric", month: "long", day: "numeric" }).format(d), "|", dtf("ar-SA-u-ca-islamic-umalqura", { year: "numeric", month: "long", day: "numeric" }).format(d), "|", dtf("en-u-ca-hebrew", { dateStyle: "long" }).format(d));
        print(dtf("ja-JP-u-ca-japanese").resolvedOptions().calendar, dtf("th-TH-u-ca-buddhist").resolvedOptions().calendar, dtf("ar-SA-u-ca-islamic-umalqura").resolvedOptions().calendar, dtf("en-u-ca-bogus").resolvedOptions().calendar, dtf("en", { calendar: "gregory" }).resolvedOptions().locale, dtf("th").resolvedOptions().calendar, dtf("en-u-ca-islamicc").resolvedOptions().calendar, dtf("en-u-ca-ethiopic-amete-alem").resolvedOptions().calendar);
        show(function () { return dtf("en", { calendar: "a" }); });
    "#;
    assert_eq!(
        printed(source),
        "令和6年3月5日 | 5 มีนาคม 2567 | ٢٤ شعبان ١٤٤٥ هـ | 25 Adar I 5784\n\
         japanese buddhist islamic-umalqura gregory en buddhist islamic-civil ethioaa\n\
         RangeError\n"
    );
}

#[test]
fn numbering_system_extension_changes_the_digits() {
    let source = r#"
        print(dtf("en-u-nu-arab", { dateStyle: "short" }).format(d), "|", dtf("zh-CN-u-nu-hanidec", { year: "numeric", month: "numeric", day: "numeric" }).format(d), "|", dtf("en", { numberingSystem: "thai", hour: "numeric", minute: "numeric" }).format(d), "|", dtf("ar-EG").resolvedOptions().numberingSystem);
    "#;
    assert_eq!(
        printed(source),
        "٣/٥/٢٤ | 二〇二四/三/五 | ๒:๐๗\u{202f}PM | arab\n"
    );
}

#[test]
fn time_zone_option_converts_the_instant() {
    let source = r#"
        var before = new Date(Date.UTC(2024, 2, 10, 6, 30)), after = new Date(Date.UTC(2024, 2, 10, 7, 30));
        var ny = dtf("en-US", { timeZone: "America/New_York", hour: "numeric", minute: "numeric", timeZoneName: "short" });
        print(ny.format(before), "|", ny.format(after), "|", dtf("en-US", { timeZone: "Asia/Shanghai", dateStyle: "short", timeStyle: "long" }).format(d), "|", dtf("en-US", { timeZone: "+05:30", timeStyle: "long" }).format(d), "|", dtf("en-US", { timeZone: "-08", timeStyle: "full" }).format(d));
        print(dtf("en-US", { timeZone: "America/New_York", dateStyle: "short", timeStyle: "short" }).format(Date.UTC(1950, 6, 1, 12)));
    "#;
    assert_eq!(
        printed(source),
        "1:30\u{202f}AM EST | 3:30\u{202f}AM EDT | 3/5/24, 10:07:09\u{202f}PM GMT+8 | 7:37:09\u{202f}PM GMT+5:30 | 6:07:09\u{202f}AM GMT-08:00\n\
         7/1/50, 8:00\u{202f}AM\n"
    );
}

#[test]
fn time_zone_names_are_canonicalized_case_insensitively() {
    // ECMA-402's 12th edition reports a zone's primary identifier: a link names its zone,
    // and Etc/UTC, Etc/GMT and GMT are UTC.
    let source = r#"
        var zones = ["america/new_york", "utc", "Etc/GMT", "Asia/Calcutta", "+0530", "-08", "etc/utc", "GMT", "US/Eastern", "EUROPE/berlin", "-00:00"];
        var out = [];
        for (var i = 0; i < zones.length; i++) out.push(dtf("en", { timeZone: zones[i] }).resolvedOptions().timeZone);
        print(out.join(" "));
    "#;
    assert_eq!(
        printed(source),
        "America/New_York UTC UTC Asia/Kolkata +05:30 -08:00 UTC UTC America/New_York Europe/Berlin +00:00\n"
    );
}

#[test]
fn an_unknown_time_zone_throws_a_range_error() {
    let source = r#"
        var zones = ["Mars/Olympus", "+25:00", "+05:30:00", "", "EST5EDT6", "+05:30.5", "−0530", "America/New_York\u0000"];
        for (var i = 0; i < zones.length; i++) show(function () { return dtf("en", { timeZone: zones[i] }); });
    "#;
    assert_eq!(printed(source), "RangeError\n".repeat(8));
}

#[test]
fn time_zone_name_formats_short_long_offset_and_generic() {
    // ICU4X joins a date and a zone with a space, Node with ", ".
    let source = r#"
        var names = ["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"];
        for (var i = 0; i < names.length; i++) print(names[i], dtf("en-US", { timeZone: "America/New_York", timeZoneName: names[i] }).format(d), "|", dtf("en-US", { timeZone: "Asia/Kolkata", timeZoneName: names[i], hour: "numeric" }).format(d), "|", dtf("de", { timeZone: "Europe/Berlin", timeZoneName: names[i], hour: "numeric" }).format(d));
    "#;
    assert_eq!(
        printed(source),
        "short 3/5/2024 EST | 7\u{202f}PM GMT+5:30 | 15 Uhr MEZ\n\
         long 3/5/2024 Eastern Standard Time | 7\u{202f}PM India Standard Time | 15 Uhr Mitteleuropäische Normalzeit\n\
         shortOffset 3/5/2024 GMT-5 | 7\u{202f}PM GMT+5:30 | 15 Uhr GMT+1\n\
         longOffset 3/5/2024 GMT-05:00 | 7\u{202f}PM GMT+05:30 | 15 Uhr GMT+01:00\n\
         shortGeneric 3/5/2024 ET | 7\u{202f}PM India Time | 15 Uhr MEZ\n\
         longGeneric 3/5/2024 Eastern Time | 7\u{202f}PM India Standard Time | 15 Uhr Mitteleuropäische Zeit\n"
    );
}

#[test]
fn the_default_time_zone_is_the_hosts() {
    let source = r#"print(dtf("en").resolvedOptions().timeZone, dtf("en-US", { timeStyle: "short" }).format(d));"#;
    assert_eq!(printed(source), "UTC 2:07\u{202f}PM\n");
    let shanghai = Clock {
        now: None,
        zone: "Asia/Shanghai",
    };
    assert_eq!(
        printed_with(shanghai, source),
        "Asia/Shanghai 10:07\u{202f}PM\n"
    );
    // A zone the data lacks is UTC.
    let unknown = Clock {
        now: None,
        zone: "Mars/Olympus",
    };
    assert_eq!(printed_with(unknown, source), "UTC 2:07\u{202f}PM\n");
}

#[test]
fn format_to_parts_labels_every_part() {
    // ICU4X's data writes the short Japanese era narrow ("R"), and the Chinese calendar's day
    // in Chinese numerals without a year name; and no flexible day period ("in the
    // afternoon" in Node).
    let source = r#"
        print(parts(dtf("en-US", { dateStyle: "full", timeStyle: "long" }).formatToParts(d)));
        print(parts(dtf("en-US", { hour: "numeric", minute: "2-digit", second: "2-digit", fractionalSecondDigits: 2, dayPeriod: "short" }).formatToParts(d)));
        print(parts(dtf("ja-JP-u-ca-japanese", { era: "short", year: "numeric", month: "numeric" }).formatToParts(d)));
        print(parts(dtf("zh-CN-u-ca-chinese", { year: "numeric", month: "long", day: "numeric" }).formatToParts(d)));
    "#;
    assert_eq!(
        printed(source),
        "weekday:Tuesday|literal:, |month:March|literal: |day:5|literal:, |year:2024|literal: at |hour:2|literal::|minute:07|literal::|second:09|literal:\u{202f}|dayPeriod:PM|literal: |timeZoneName:UTC\n\
         hour:2|literal::|minute:07|literal::|second:09|literal:.|fractionalSecond:12|literal:\u{202f}|dayPeriod:PM\n\
         era:R|year:6|literal:/|month:3\n\
         relatedYear:2024|literal:年|month:正月|day:廿五\n"
    );
}

#[test]
fn format_range_collapses_the_shared_fields_and_marks_shared_parts() {
    // ICU4X 2.4's German range pattern of long dates names a month width whose names its
    // data does not load, so the two dates are written whole: Node writes "5.–7. März 2024".
    let source = r#"
        var e = new Date(Date.UTC(2024, 2, 7, 10, 0)), f = new Date(Date.UTC(2024, 4, 1, 10, 0)), g = new Date(Date.UTC(2024, 2, 5, 16, 30));
        var r = dtf("en-US", { dateStyle: "medium" });
        print(r.formatRange(d, e), "|", r.formatRange(d, f), "|", r.formatRange(d, d), "|", dtf("en-US", { hour: "numeric", minute: "numeric" }).formatRange(d, g), "|", dtf("de", { dateStyle: "long" }).formatRange(d, e));
        print(parts(r.formatRangeToParts(d, e)));
        print(parts(r.formatRangeToParts(d, d)));
        show(function () { return r.formatRange(d); });
        show(function () { return r.formatRange(undefined, d); });
        show(function () { return r.formatRange(d, NaN); });
    "#;
    assert_eq!(
        printed(source),
        "Mar 5\u{2009}–\u{2009}7, 2024 | Mar 5\u{2009}–\u{2009}May 1, 2024 | Mar 5, 2024 | 2:07\u{2009}–\u{2009}4:30\u{202f}PM | 5. März 2024\u{2009}–\u{2009}7. März 2024\n\
         month:Mar/shared|literal: /shared|day:5/startRange|literal:\u{2009}–\u{2009}/shared|day:7/endRange|literal:, /shared|year:2024/shared\n\
         month:Mar/shared|literal: /shared|day:5/shared|literal:, /shared|year:2024/shared\n\
         TypeError\nTypeError\nRangeError\n"
    );
}

#[test]
fn format_range_of_dates_alike_in_every_shown_field_is_the_one_date() {
    // A millisecond apart, so that only fields the format does not show differ.
    let source = r#"
        var a = new Date(Date.UTC(2019, 7, 10, 1, 2, 3, 234)), b = new Date(a.getTime() + 1);
        var styles = [{ year: "numeric", month: "short", day: "numeric" }, { month: "short", day: "numeric", minute: "numeric" }, { dateStyle: "long", timeStyle: "short" }];
        for (var i = 0; i < styles.length; i++) {
            var f = dtf("en", merged(styles[i], { timeZone: "UTC" }));
            print(f.formatRange(a, b), "|", parts(f.formatRangeToParts(a, b)).replace(/\/shared/g, "") === parts(f.formatToParts(a)));
        }
        print(parts(dtf("en", { dateStyle: "long", timeZone: "UTC" }).formatRangeToParts(a, b)));
        // ICU4X has no minute-and-second format, so this one shows the hour too.
        var ms = dtf("en", { minute: "numeric", second: "numeric", timeZone: "UTC" });
        print(parts(ms.formatRangeToParts(a, b)).replace(/\/shared/g, "") === parts(ms.formatToParts(a)));
    "#;
    assert_eq!(
        printed(source),
        "Aug 10, 2019 | true\nAug 10, 1:02\u{202f}AM | true\nAugust 10, 2019 at 1:02\u{202f}AM | true\n\
         month:August/shared|literal: /shared|day:10/shared|literal:, /shared|year:2019/shared\ntrue\n"
    );
}

#[test]
fn format_without_a_date_uses_the_host_clock_and_throws_when_it_has_none() {
    let source = r#"
        var f = dtf("en-US", { dateStyle: "short", timeStyle: "short" });
        show(function () { return f.format(); });
        show(function () { return f.format(undefined); });
        show(function () { return f.formatToParts().length; });
    "#;
    let clock = Clock {
        now: Some(1_700_000_000_000.0),
        zone: "UTC",
    };
    assert_eq!(
        printed_with(clock, source),
        "11/14/23, 10:13\u{202f}PM\n11/14/23, 10:13\u{202f}PM\n11\n"
    );
    assert_eq!(printed(source), "TypeError\nTypeError\nTypeError\n");
}

#[test]
fn an_invalid_date_throws_a_range_error() {
    // The first time value is year -271,821 of the proleptic Gregorian calendar: ICU4X writes
    // its era, Node its year of the era alone.
    let source = r#"
        show(function () { return dtf("en").format(NaN); });
        show(function () { return dtf("en").format(8.64e15 + 1); });
        show(function () { return dtf("en").formatToParts(new Date(NaN)); });
        show(function () { return new Date(NaN).toLocaleString(); });
        print(dtf("en").format(0), "|", dtf("en").format(-8.64e15), "|", dtf("en").format("0"));
    "#;
    assert_eq!(
        printed(source),
        "RangeError\nRangeError\nRangeError\nInvalid Date\n1/1/1970 | 4/20/271822 BC | 1/1/1970\n"
    );
}

#[test]
fn date_to_locale_string_methods_take_locales_and_options_with_their_defaults() {
    // ICU4X writes German numeric dates with two-digit days and months, and has no field
    // set of a year alone with a time: Node writes "5.3.2024" and "2024, 2:07:09 PM".
    let source = r#"
        print(d.toLocaleString("en-US"), "|", d.toLocaleDateString("en-US"), "|", d.toLocaleTimeString("en-US"), "|", d.toLocaleString("de"));
        print(d.toLocaleDateString("ja", { month: "long" }), "|", d.toLocaleTimeString("en-US", { hour: "numeric" }), "|", d.toLocaleDateString("en-US", { hour: "numeric" }), "|", d.toLocaleTimeString("en-US", { year: "numeric" }), "|", d.toLocaleString("en-US", { dateStyle: "short" }));
        show(function () { return d.toLocaleDateString("en", { timeStyle: "short" }); });
        show(function () { return d.toLocaleTimeString("en", { dateStyle: "short" }); });
        print(d.toLocaleString(), "|", d.toLocaleDateString(), "|", d.toLocaleTimeString());
        show(function () { return Date.prototype.toLocaleString.call({}); });
    "#;
    assert_eq!(
        printed(source),
        "3/5/2024, 2:07:09\u{202f}PM | 3/5/2024 | 2:07:09\u{202f}PM | 05.03.2024, 14:07:09\n\
         3月 | 2\u{202f}PM | 3/5/2024, 2\u{202f}PM | Mar 5, 2024, 2:07:09\u{202f}PM | 3/5/24\n\
         TypeError\nTypeError\n\
         3/5/2024, 2:07:09\u{202f}PM | 3/5/2024 | 2:07:09\u{202f}PM\n\
         TypeError\n"
    );
}

#[test]
fn resolved_options_report_the_resolved_calendar_numbering_system_and_time_zone() {
    // The components are those of the pattern ICU4X chose: a two-digit day aligns the month
    // as two digits, and the Chinese calendar's default shows the related year; Node reports
    // month=short and no year there.
    let source = r#"
        print(keys(dtf("en-US").resolvedOptions()));
        print(keys(dtf("ja-JP-u-ca-japanese-nu-fullwide-hc-h11", { timeZone: "Asia/Tokyo", dateStyle: "long", timeStyle: "short" }).resolvedOptions()));
        print(keys(dtf("de", { weekday: "short", era: "short", year: "numeric", month: "short", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "numeric", fractionalSecondDigits: 2, timeZoneName: "longOffset", timeZone: "+01:00", hour12: true }).resolvedOptions()));
        print(keys(dtf("en", { calendar: "islamic-civil", numberingSystem: "arab", hourCycle: "h11", hour: "numeric" }).resolvedOptions()));
        print(keys(dtf("en-u-ca-chinese").resolvedOptions()));
    "#;
    assert_eq!(
        printed(source),
        "locale=en-US,calendar=gregory,numberingSystem=latn,timeZone=UTC,year=numeric,month=numeric,day=numeric\n\
         locale=ja-JP-u-ca-japanese-hc-h11-nu-fullwide,calendar=japanese,numberingSystem=fullwide,timeZone=Asia/Tokyo,hourCycle=h11,hour12=true,dateStyle=long,timeStyle=short\n\
         locale=de,calendar=gregory,numberingSystem=latn,timeZone=+01:00,hourCycle=h12,hour12=true,weekday=short,era=short,year=numeric,month=2-digit,day=2-digit,hour=2-digit,minute=2-digit,second=2-digit,fractionalSecondDigits=2,timeZoneName=longOffset\n\
         locale=en,calendar=islamic-civil,numberingSystem=arab,timeZone=UTC,hourCycle=h11,hour12=true,hour=numeric\n\
         locale=en-u-ca-chinese,calendar=chinese,numberingSystem=latn,timeZone=UTC,year=numeric,month=numeric,day=numeric\n"
    );
}

#[test]
fn a_format_is_charged_for_each_part_it_makes() {
    // "Tuesday, March 5, 2024 at 2:07:09 PM Coordinated Universal Time" has 17 parts.
    let mut host = Host::new();
    host.run(
        "setup.js",
        "var f = new Intl.DateTimeFormat('en', { dateStyle: 'full', timeStyle: 'full' });",
    )
    .unwrap();
    let before = host.rt.fuel_used();
    host.run("work.js", "f.format(0);").unwrap();
    let used = host.rt.fuel_used() - before - "f.format(0);".len() as u64;
    assert!(used >= 17, "{used}");
}

#[test]
fn date_time_format_called_on_one_of_its_instances_chains_through_a_symbol() {
    let source = r#"
        var o = Object.create(Intl.DateTimeFormat.prototype);
        var r = Intl.DateTimeFormat.call(o, "en", { timeZone: "UTC" });
        var symbols = Object.getOwnPropertySymbols(o);
        print(r === o, symbols.length, String(symbols[0]));
        print(Intl.DateTimeFormat.prototype.resolvedOptions.call(o).locale, Object.getOwnPropertyDescriptor(Intl.DateTimeFormat.prototype, "format").get.call(o)(0));
        show(function () { return Intl.DateTimeFormat.prototype.formatToParts.call(o, 0); });
        show(function () { return Intl.Collator.call(Object.create(Intl.Collator.prototype)) instanceof Intl.Collator; });
    "#;
    assert_eq!(
        printed(source),
        "true 1 Symbol(IntlLegacyConstructedSymbol)\nen 1/1/1970\nTypeError\ntrue\n"
    );
}
