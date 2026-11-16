//! `Date`: time values and their range, local time through the host's time zone, the
//! host's clock, parsing, the formats, the setters, `Symbol.toPrimitive` and Annex B. The
//! expected output of a program is what Node 24 prints for it in the time zone named beside
//! it, or official QuickJS's where the test says so.

mod quickjs;

use luna_js::embed::TimeZone;
use luna_js::testing::oracle::{difference, program, run};
use luna_js::testing::{Embedder, Host, summer_time};
use quickjs::quickjs;

/// Asia/Kolkata's offset: five and a half hours ahead of UTC since 1945.
const KOLKATA: f64 = 5.5 * 3_600_000.0;

/// Runs `source` with an embedder whose clock stands at `now` and whose zone is `zone`, and
/// returns what it printed; fails on an exception.
fn printed_with(now: Option<f64>, zone: TimeZone, source: &str) -> String {
    let mut host = Host::new();
    host.rt.set_host(Box::new(Embedder { now, zone }));
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// What `source` prints on luna-js and on official QuickJS, both in UTC, when it differs.
fn compare(name: &str, source: &str) -> Option<String> {
    let program = program(source);
    let (luna, oracle) = (run(&program).unwrap(), quickjs(&program).unwrap());
    difference(name, &luna, &oracle)
}

#[test]
fn time_values_cover_plus_minus_8_64e15_ms_and_time_clip_gives_nan_beyond() {
    // Node in UTC.
    let source = r#"
        var max = new Date(8.64e15), min = new Date(-8.64e15);
        print(max.getTime(), min.getTime(), max.toISOString(), min.toISOString());
        print(new Date(8.64e15 + 1).getTime(), new Date(-8.64e15 - 1).getTime(), new Date(Infinity).getTime(), new Date(NaN).getTime());
        print(Date.UTC(275760, 8, 13), Date.UTC(275760, 8, 13, 0, 0, 0, 1), Date.UTC(-271821, 3, 20), Date.UTC(-271821, 3, 19, 23, 59, 59, 999));
        print(new Date(1.9).getTime(), new Date(-1.9).getTime(), 1 / new Date(-0).getTime(), 1 / new Date(-0.5).getTime());
        var d = new Date(0); print(d.setTime(8.64e15 + 1), d.getTime(), d.setTime(-8.64e15), d.setTime('12'), d.setTime());
        print(new Date(2e15).getUTCFullYear(), new Date(-6e13).toISOString(), new Date(-62198755200000).toISOString(), new Date(253402300800000).toISOString());
        print(Date.UTC(99, 0), Date.UTC(100, 0), Date.UTC(-1, 0), Date.UTC(1970, 0, 1, 0, 0, 0, 0.9), Date.UTC(1970, 12, 0), Date.UTC(1970, -1, 32), Date.UTC(1e20));
        print(new Date(2020, 0, 1, 0, 0, 0, 0).getTime() === Date.UTC(2020, 0, 1), typeof Date.UTC(), Date.UTC(NaN), Date.UTC(2020, Infinity));
    "#;
    let expected = r#"8640000000000000 -8640000000000000 +275760-09-13T00:00:00.000Z -271821-04-20T00:00:00.000Z
NaN NaN NaN NaN
8640000000000000 NaN -8640000000000000 NaN
1 -1 Infinity Infinity
NaN NaN -8640000000000000 12 NaN
65347 0068-09-03T13:20:00.000Z -000001-01-01T00:00:00.000Z +010000-01-01T00:00:00.000Z
915148800000 -59011459200000 -62198755200000 0 31449600000 0 NaN
true number NaN NaN
"#;
    assert_eq!(printed_with(None, TimeZone::Fixed(0.0), source), expected);
}

#[test]
fn local_time_follows_the_host_s_time_zone() {
    // Node in Asia/Kolkata.
    let source = r#"
        var d = new Date(Date.UTC(2020, 0, 1, 0, 0));
        print(d.getHours(), d.getMinutes(), d.getDate(), d.getUTCHours(), d.getTimezoneOffset(), d.getDay());
        print(new Date(2020, 0, 1).toISOString(), new Date(2020, 0, 1).getTime() - Date.UTC(2020, 0, 1));
        print(Date.parse('2020-01-01T00:00') - Date.parse('2020-01-01T00:00Z'), Date.parse('2020-01-01') - Date.UTC(2020, 0, 1));
        var e = new Date(Date.UTC(2020, 5, 30, 20, 0)); print(e.getDate(), e.getMonth(), e.getHours(), e.getMinutes(), e.getUTCDate());
        e.setHours(0); print(e.toISOString()); e.setUTCHours(0); print(e.toISOString()); e.setDate(15); print(e.toISOString());
        print(new Date(1950, 6, 4, 12).getTimezoneOffset(), new Date(2100, 11, 31, 23, 59).toISOString());
    "#;
    let expected = r#"5 30 1 0 -330 3
2019-12-31T18:30:00.000Z -19800000
-19800000 0
1 6 1 30 30
2020-06-30T19:00:00.000Z
2020-06-30T00:00:00.000Z
2020-06-15T00:00:00.000Z
-330 2100-12-31T18:29:00.000Z
"#;
    assert_eq!(
        printed_with(None, TimeZone::Fixed(KOLKATA), source),
        expected
    );
}

#[test]
fn a_dst_gap_and_overlap_resolve_as_ecma_262_s_local_time_says() {
    // Node in Europe/Berlin.
    let source = r#"
        function at(y, mo, d, h, mi) { var t = new Date(y, mo, d, h, mi); return t.toISOString() + ' ' + t.getHours() + ':' + t.getMinutes() + ' ' + t.getTimezoneOffset(); }
        print(at(2021, 2, 28, 1, 59), at(2021, 2, 28, 2, 0), at(2021, 2, 28, 2, 30), at(2021, 2, 28, 3, 0));
        print(at(2021, 9, 31, 1, 59), at(2021, 9, 31, 2, 0), at(2021, 9, 31, 2, 30), at(2021, 9, 31, 3, 0));
        var u = Date.UTC(2021, 9, 31, 0, 30), v = Date.UTC(2021, 9, 31, 1, 30);
        print(new Date(u).getHours(), new Date(v).getHours(), new Date(u).getTimezoneOffset(), new Date(v).getTimezoneOffset());
        print(new Date(2021, 0, 15).getTimezoneOffset(), new Date(2021, 6, 15).getTimezoneOffset(), Date.parse('2021-03-28T02:30') === Date.UTC(2021, 2, 28, 1, 30));
        var s = new Date(2021, 2, 27, 2, 30); s.setDate(28); print(s.toISOString(), s.getHours());
    "#;
    let expected = r#"2021-03-28T00:59:00.000Z 1:59 -60 2021-03-28T01:00:00.000Z 3:0 -120 2021-03-28T01:30:00.000Z 3:30 -120 2021-03-28T01:00:00.000Z 3:0 -120
2021-10-30T23:59:00.000Z 1:59 -120 2021-10-31T00:00:00.000Z 2:0 -120 2021-10-31T00:30:00.000Z 2:30 -120 2021-10-31T02:00:00.000Z 3:0 -60
2 2 -120 -60
-60 -120 true
2021-03-28T01:30:00.000Z 3
"#;
    assert_eq!(printed_with(None, summer_time(), source), expected);
}

#[test]
fn date_parse_reads_the_iso_format_with_and_without_offsets() {
    // Node in Asia/Kolkata.
    let source = r#"
        var forms = ['2020', '2020-06', '2020-06-15', '2020-06-15T10:20', '2020-06-15T10:20:30', '2020-06-15T10:20:30.5', '2020-06-15T10:20:30.123Z', '2020-06-15T10:20+02:00', '2020-06-15T10:20:30.1234-0130', '2020-06-15T24:00', '2020-06-15T24:00:00.000Z', '2020-06-15T24:00:01', '+002020-06-15', '-000001-01-01T00:00:00Z', '+275760-09-13T00:00:00Z', '+275760-09-13T00:00:00.001Z', '-271821-04-20T00:00:00Z', '-271821-04-19T23:59:59.999Z', '-000000-01-01T00:00:00Z', '2020-13-01', '2020-02-30', '2020-06-15T25:00', '2020-06-15T10:60', '2020-06-15T10:20Zx', '2020-06-15 10:20', '20200615', '2020-6-15', '2020-06-15T10'];
        var out = [];
        for (var i = 0; i < forms.length; i++) { var t = Date.parse(forms[i]); out.push(forms[i] + ' ' + (isNaN(t) ? 'NaN' : new Date(t).toISOString())); }
        print(out.join('\n'));
    "#;
    let expected = r#"2020 2020-01-01T00:00:00.000Z
2020-06 2020-06-01T00:00:00.000Z
2020-06-15 2020-06-15T00:00:00.000Z
2020-06-15T10:20 2020-06-15T04:50:00.000Z
2020-06-15T10:20:30 2020-06-15T04:50:30.000Z
2020-06-15T10:20:30.5 2020-06-15T04:50:30.500Z
2020-06-15T10:20:30.123Z 2020-06-15T10:20:30.123Z
2020-06-15T10:20+02:00 2020-06-15T08:20:00.000Z
2020-06-15T10:20:30.1234-0130 2020-06-15T11:50:30.123Z
2020-06-15T24:00 2020-06-15T18:30:00.000Z
2020-06-15T24:00:00.000Z 2020-06-16T00:00:00.000Z
2020-06-15T24:00:01 NaN
+002020-06-15 2020-06-15T00:00:00.000Z
-000001-01-01T00:00:00Z -000001-01-01T00:00:00.000Z
+275760-09-13T00:00:00Z +275760-09-13T00:00:00.000Z
+275760-09-13T00:00:00.001Z NaN
-271821-04-20T00:00:00Z -271821-04-20T00:00:00.000Z
-271821-04-19T23:59:59.999Z NaN
-000000-01-01T00:00:00Z NaN
2020-13-01 NaN
2020-02-30 2020-03-01T00:00:00.000Z
2020-06-15T25:00 NaN
2020-06-15T10:60 NaN
2020-06-15T10:20Zx NaN
2020-06-15 10:20 2020-06-15T04:50:00.000Z
20200615 NaN
2020-6-15 2020-06-14T18:30:00.000Z
2020-06-15T10 NaN
"#;
    assert_eq!(
        printed_with(None, TimeZone::Fixed(KOLKATA), source),
        expected
    );
}

#[test]
fn setters_coerce_every_argument_before_reading_the_time_value() {
    // Node in UTC.
    let source = r#"
        var log = [];
        function v(name, value) { return { valueOf: function () { log.push(name); return value; } }; }
        var d = new Date(NaN);
        print(d.setHours(v('h', 1), v('m', 2), v('s', 3), v('ms', 4)), log.join());
        log = []; print(d.setMilliseconds(v('ms', 1)), d.setUTCSeconds(v('s', 1), v('ms', 2)), d.setMonth(v('mo', 1), v('d', 2)), log.join());
        log = []; print(d.setFullYear(v('y', 2000), v('mo', 1), v('d', 3)), new Date(d).toISOString(), log.join());
        var e = new Date(Date.UTC(2000, 0, 1));
        print(e.setUTCMinutes(v('m', 30), { valueOf: function () { e.setTime(0); return 5; } }), e.toISOString());
        var f = new Date(0); print(f.setUTCDate(), f.getTime(), new Date(0).setUTCHours(1, NaN), new Date(0).setUTCMonth(1, undefined));
        var g = new Date(Date.UTC(2020, 0, 31)); g.setUTCMonth(1); print(g.toISOString());
        var h = new Date(Date.UTC(2020, 1, 29)); h.setUTCFullYear(2021); print(h.toISOString(), h.setUTCFullYear(2024, 1, 29), new Date(h).toISOString());
        try { Date.prototype.setHours.call({}, 1); } catch (x) { print(x.constructor.name); }
        print(Date.prototype.setHours.length, Date.prototype.setUTCMinutes.length, Date.prototype.setFullYear.length, Date.prototype.setMonth.length, Date.prototype.setSeconds.length, Date.prototype.setDate.length);
    "#;
    let expected = r#"NaN h,m,s,ms
NaN NaN NaN ms,s,ms,mo,d
949536000000 2000-02-03T00:00:00.000Z y,mo,d
946686605000 2000-01-01T00:30:05.000Z
NaN NaN NaN NaN
2020-03-02T00:00:00.000Z
2021-03-01T00:00:00.000Z 1709164800000 2024-02-29T00:00:00.000Z
TypeError
4 3 3 2 2 1
"#;
    assert_eq!(printed_with(None, TimeZone::Fixed(0.0), source), expected);
}

#[test]
fn symbol_to_primitive_prefers_string_for_default() {
    // Node in UTC.
    let source = r#"
        var d = new Date(0), p = Date.prototype[Symbol.toPrimitive];
        print(typeof (d + 1), d - 1, typeof `${d}`, d * 1, d == d.toString(), d < 1, +d);
        print(typeof p.call(d, 'default'), typeof p.call(d, 'string'), p.call(d, 'number'));
        var bad = ['', 'Number', 'integer', undefined, 1]; var r = [];
        for (var i = 0; i < bad.length; i++) { try { p.call(d, bad[i]); r.push('ok'); } catch (e) { r.push(e.constructor.name); } } print(r.join());
        try { p.call(1, 'number'); } catch (e) { print(e.constructor.name); }
        var o = { valueOf: function () { return 7; }, toString: function () { return 'str'; } };
        print(p.call(o, 'default'), p.call(o, 'number'), p.length, p.name);
        var desc = Object.getOwnPropertyDescriptor(Date.prototype, Symbol.toPrimitive); print(desc.writable, desc.enumerable, desc.configurable);
        print(d.toJSON(), new Date(NaN).toJSON(), Date.prototype.toJSON.call({ toISOString: function () { return 'iso'; }, valueOf: function () { return 1; } }));
        print(Date.prototype.toJSON.call({ valueOf: function () { return Infinity; } }));
    "#;
    let expected = r#"string -1 string 0 true true 0
string string 0
TypeError,TypeError,TypeError,TypeError,TypeError
TypeError
str 7 1 [Symbol.toPrimitive]
false false true
1970-01-01T00:00:00.000Z null iso
null
"#;
    assert_eq!(printed_with(None, TimeZone::Fixed(0.0), source), expected);
}

#[test]
fn get_year_set_year_and_to_gmt_string_follow_annex_b() {
    // Node in UTC.
    let source = r#"
        var d = new Date(Date.UTC(2020, 0, 1));
        print(d.getYear(), new Date(Date.UTC(1899, 0, 1)).getYear(), new Date(NaN).getYear());
        print(d.setYear(99), d.getUTCFullYear(), d.setYear(2005), d.getUTCFullYear(), d.setYear(-1), d.getUTCFullYear(), d.setYear(99.9), d.getUTCFullYear());
        print(d.setYear(NaN), d.getTime(), new Date(NaN).setYear(2000), new Date(NaN).setYear(5) === Date.UTC(1905, 0, 1));
        print(Date.prototype.toGMTString === Date.prototype.toUTCString, Date.prototype.toGMTString.name, new Date(Date.UTC(2020, 0, 1, 13, 4, 5)).toGMTString());
        print(Date.prototype.getYear.length, Date.prototype.setYear.length, Date.prototype.setYear.name);
        try { Date.prototype.getYear.call({}); } catch (e) { print(e.constructor.name); }
    "#;
    let expected = r#"120 -1 NaN
915148800000 1999 1104537600000 2005 -62198755200000 -1 915148800000 1999
NaN NaN 946684800000 true
true toUTCString Wed, 01 Jan 2020 13:04:05 GMT
0 1 setYear
TypeError
"#;
    assert_eq!(printed_with(None, TimeZone::Fixed(0.0), source), expected);
}

#[test]
fn the_default_time_zone_is_utc() {
    let mut host = Host::new();
    let source = "print(new Date(2020, 0, 1).getTime() === Date.UTC(2020, 0, 1), new Date(0).getTimezoneOffset(),
        new Date(0).toString(), new Date(Date.UTC(2021, 6, 1, 15)).getHours(),
        Date.parse('2020-01-01T00:00') === Date.UTC(2020, 0, 1));";
    host.run("test.js", source).unwrap();
    assert_eq!(
        host.take_output(),
        "true 0 Thu Jan 01 1970 00:00:00 GMT+0000 15 true\n"
    );
}

#[test]
fn date_now_reads_the_host_clock_and_a_host_without_one_fails_the_call_as_it_says() {
    let source = "print(Date.now(), new Date().getTime(), typeof Date(), Date() === new Date(1600000000123).toString(),
        Date(1, 2, 3) === Date(), new Date(1600000000123.9).getTime());";
    assert_eq!(
        printed_with(Some(1_600_000_000_123.0), TimeZone::Fixed(0.0), source),
        "1600000000123 1600000000123 string true true 1600000000123\n"
    );
    for source in ["Date.now()", "new Date()", "Date()"] {
        let mut host = Host::new();
        let thrown = host.run("test.js", source).unwrap_err();
        assert_eq!(
            host.describe(&thrown),
            "TypeError: the host gives no clock",
            "{source}"
        );
    }
    // A Date made from a value needs no clock.
    let mut host = Host::new();
    host.run("test.js", "print(new Date(5).getTime(), Date.UTC(2000, 0))")
        .unwrap();
    assert_eq!(host.take_output(), "5 946684800000\n");
}

#[test]
fn date_parse_of_other_forms_matches_official_quickjs() {
    let source = r#"
        var forms = ['Tue Mar 01 2022', 'Tue Mar 01 2022 10:20:30 GMT+0100', 'Tue, 01 Mar 2022 10:20:30 GMT',
            'Mar 1 2022', '1 Mar 2022', 'March 1, 2022 10:20 PM', '3/1/2022', '3/1/22', '2022/03/01 10:20:30',
            'Tue, 1 Mar 2022 10:20:30 +0530', 'Tue, 01 Mar 2022 10:20:30 EST', '01 Mar 2022 10:20:30 PDT',
            'Mar 1 2022 12:00 AM', 'Mar 1 2022 12:30 PM', 'Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)',
            'Sat, 01 Jan -0001 00:00:00 GMT', '-1 Jan 1', 'Jan 1 99', 'Jan 1 49', 'Jan 1 50', '2022 Mar', 'Mar 2022',
            '12:30', 'garbage', '', ' ', 'Mar', '1 2 3 4', 'Mar 32 2022', 'Feb 30 2022', 'Mar 1 2022 24:00',
            'Mar 1 2022 25:00', '(comment) Mar 1 2022', 'Mar 1 2022 (unclosed', 'Mar 1 2022)', 'Tue Mar 01 2022 10:20:30 GMT+01',
            'Tue Mar 01 2022 10:20:30 GMT+1', 'Tue Mar 01 2022 10:20:30 +01:30', '2022-03-01 10:20:30.5 Z',
            'Mar 1, 2022, 10:20:30.123', '2022-03-01T10:20:30+05', '−000001-01-01T00:00:00Z',
            'Mar 1 2022 10:20:30 ' + 'x'.repeat(200), 'x'.repeat(130) + ' Mar 1 2022', 'Mar 1 2022 €'];
        for (var i = 0; i < forms.length; i++) print(i, Date.parse(forms[i]));
        var times = [0, 1646130030000, -62198755200000, 8.64e15, -8.64e15, 951782400000, 1709164800123];
        for (var j = 0; j < times.length; j++) {
            var d = new Date(times[j]);
            print(j, Date.parse(d.toString()) === times[j] - times[j] % 1000, Date.parse(d.toUTCString()) === times[j] - times[j] % 1000,
                Date.parse(d.toISOString()) === times[j]);
        }
    "#;
    if let Some(difference) = compare("other forms", source) {
        panic!("{difference}");
    }
}

#[test]
fn to_string_to_utc_string_and_to_iso_string_print_ecma_262_s_formats() {
    let source = r#"
        var times = [0, 1646130030123, -1, -62198755200000, -62167219200000, 253402300799999, 253402300800000,
            8.64e15, -8.64e15, 951782400000, -2208988800000];
        for (var i = 0; i < times.length; i++) {
            var d = new Date(times[i]);
            print(d.toString(), '|', d.toUTCString(), '|', d.toISOString(), '|', d.toDateString(), '|', d.toTimeString(), '|', d.toJSON());
        }
        var bad = new Date(NaN);
        print(bad.toString(), bad.toUTCString(), bad.toDateString(), bad.toTimeString(), String(bad), bad.toJSON());
        try { bad.toISOString(); } catch (e) { print(e.constructor.name); }
        print(Object.prototype.toString.call(bad), typeof Date.prototype, Object.prototype.toString.call(Date.prototype));
        try { Date.prototype.toString.call({}); } catch (e) { print(e.constructor.name); }
    "#;
    if let Some(difference) = compare("formats", source) {
        panic!("{difference}");
    }
    assert_eq!(
        printed_with(
            None,
            TimeZone::Fixed(-KOLKATA),
            "print(new Date(0).toString(), new Date(0).toLocaleString(), new Date(0).toLocaleDateString(), new Date(0).toLocaleTimeString());"
        ),
        match cfg!(feature = "intl") {
            // Intl.DateTimeFormat's, in the host's zone.
            true =>
                "Wed Dec 31 1969 18:30:00 GMT-0530 12/31/1969, 6:30:00\u{202f}PM 12/31/1969 6:30:00\u{202f}PM\n",
            false =>
                "Wed Dec 31 1969 18:30:00 GMT-0530 12/31/1969, 06:30:00 PM 12/31/1969 06:30:00 PM\n",
        }
    );
}

/// What `source` prints on Node in Europe/Berlin, with `print` as luna-js's test hosts have
/// it and each `toString`'s zone name in parentheses left out, which luna-js does not
/// write; `None` when Node is not installed.
fn printed_by_node_in_berlin(source: &str) -> Option<String> {
    let prelude = "globalThis.print = (...values) => console.log(values.map(String).join(' '));";
    let ran = std::process::Command::new("node")
        .env("TZ", "Europe/Berlin")
        .arg("-e")
        .arg(format!("{prelude}\n{source}"))
        .output();
    let Ok(ran) = ran else {
        eprintln!("skipped: node is not installed");
        return None;
    };
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let printed = String::from_utf8(ran.stdout).expect("UTF-8");
    let mut kept = String::new();
    for line in printed.lines() {
        let mut line = line.to_string();
        while let Some(start) = line.find(" (") {
            let end = line[start..]
                .find(')')
                .map_or(line.len(), |end| start + end + 1);
            line.replace_range(start..end, "");
        }
        kept.push_str(&line);
        kept.push('\n');
    }
    Some(kept)
}

/// Local times, their fields and texts, and the setters, around the changes of the zone at
/// the UTC times `changes` (in milliseconds).
fn around_changes(changes: &[f64]) -> String {
    let changes: Vec<String> = changes.iter().map(f64::to_string).collect();
    format!(
        r#"
        var changes = [{}];
        function show(d) {{
            print(d.getTime(), d.toString(), d.toDateString(), d.toTimeString(), d.getTimezoneOffset(),
                d.getFullYear(), d.getMonth(), d.getDate(), d.getDay(), d.getHours(), d.getMinutes());
        }}
        for (var i = 0; i < changes.length; i++) {{
            var change = changes[i];
            // Each UTC half hour from two hours before the change to two after.
            for (var t = change - 7200000; t <= change + 7200000; t += 1800000) show(new Date(t));
            // Each local half hour across the wall times the change skips or repeats.
            var before = new Date(change - 7200000);
            for (var k = 0; k < 9; k++) {{
                var d = new Date(before.getFullYear(), before.getMonth(), before.getDate(), before.getHours(), 30 * k);
                show(d);
                print(Date.parse(d.toString()), Date.parse(d.toISOString().slice(0, 16)));
            }}
            // Setters that land in the skipped or repeated wall times, from a day before.
            var day = new Date(change - 86400000);
            var s = new Date(day); s.setDate(s.getDate() + 1); show(s);
            s = new Date(day); s.setHours(s.getHours() + 24, 30); show(s);
            s = new Date(day); s.setMinutes(s.getMinutes() + 24 * 60 + 15); show(s);
            s = new Date(day); s.setTime(change); s.setMinutes(15); show(s);
            s = new Date(change - 3600000); s.setSeconds(30 * 60); show(s);
            s = new Date(change); s.setMonth(s.getMonth()); s.setFullYear(s.getFullYear() - 1); show(s);
            s = new Date(change); s.setUTCHours(s.getUTCHours() + 1); show(s);
        }}
        "#,
        changes.join(", ")
    )
}

#[test]
fn local_time_around_2022_s_changes_matches_node_in_europe_berlin() {
    // 01:00 UTC on 27 March and 30 October 2022, and a winter and a summer day.
    let changes = [
        1648342800000.0,
        1667091600000.0,
        1641038400000.0,
        1656676800000.0,
    ];
    let source = around_changes(&changes);
    let Some(node) = printed_by_node_in_berlin(&source) else {
        return;
    };
    let luna = printed_with(None, summer_time(), &source);
    let first = luna.lines().zip(node.lines()).position(|(a, b)| a != b);
    assert!(
        first.is_none() && luna.lines().count() == node.lines().count(),
        "first difference at line {first:?}:\n  luna-js: {:?}\n  node:    {:?}",
        first.and_then(|n| luna.lines().nth(n)),
        first.and_then(|n| node.lines().nth(n))
    );
}

#[test]
fn local_time_from_1900_on_matches_node_in_europe_berlin_s_zone() {
    // Berlin's changes of offset from 1900 to 2037 as Node's zone data has them, found hour
    // by hour, the zone of luna-js made of them.
    let find = "
        var last = new Date(Date.UTC(1900, 0, 1)).getTimezoneOffset(), out = [Date.UTC(1900, 0, 1) + ' ' + last];
        for (var t = Date.UTC(1900, 0, 1); t < Date.UTC(2038, 0, 1); t += 3600000) {
            var offset = new Date(t).getTimezoneOffset();
            if (offset !== last) {
                var at = t - 3600000;
                while (new Date(at).getTimezoneOffset() === last) at += 60000;
                out.push(at + ' ' + offset); last = offset;
            }
        }
        print(out.join(','));";
    let Some(found) = printed_by_node_in_berlin(find) else {
        return;
    };
    let table: Vec<(f64, f64)> = found
        .trim()
        .split(',')
        .map(|entry| {
            let (at, offset) = entry.split_once(' ').unwrap();
            (
                at.parse().unwrap(),
                -offset.parse::<f64>().unwrap() * 60_000.0,
            )
        })
        .collect();
    assert!(table.len() > 100, "{} changes", table.len());
    let changes: Vec<f64> = table[1..].iter().map(|(at, _)| *at).collect();
    let zone = std::sync::Arc::new(table);
    let offset_at = move |t: f64| {
        let after = zone.partition_point(|(at, _)| *at <= t);
        zone[after.max(1) - 1].1
    };
    let source = around_changes(&changes);
    let node = printed_by_node_in_berlin(&source).expect("node ran before");
    let luna = printed_with(
        None,
        TimeZone::Varying(std::sync::Arc::new(offset_at)),
        &source,
    );
    let first = luna.lines().zip(node.lines()).position(|(a, b)| a != b);
    assert!(
        first.is_none() && luna.lines().count() == node.lines().count(),
        "first difference at line {first:?}:\n  luna-js: {:?}\n  node:    {:?}",
        first.and_then(|n| luna.lines().nth(n)),
        first.and_then(|n| node.lines().nth(n))
    );
}
