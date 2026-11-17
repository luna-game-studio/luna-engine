//! Intl's work on long inputs is charged as it is done: each unit of fuel a format, a
//! comparison or a negotiation pays takes about as long as a loop's, so no input runs long
//! on a small budget.

#![cfg(feature = "intl")]

use std::sync::Arc;

use luna_js::intl::Data;
use luna_js::limits::{Fuel, Limits};
use luna_js::testing::Host;

/// The seconds a unit of fuel took in `work`, run once after `setup`, the least of three runs.
fn time_per_unit(setup: &str, work: &str) -> f64 {
    time_per_unit_with(None, setup, work)
}

/// [`time_per_unit`] in a runtime that reads `data`, or the compiled data when `None`.
fn time_per_unit_with(data: Option<&Arc<Data>>, setup: &str, work: &str) -> f64 {
    (0..3)
        .map(|_| {
            let mut host = Host::with_limits(Limits {
                fuel: Fuel::Units(1 << 50),
                ..Limits::default()
            });
            if let Some(data) = data {
                host.rt.set_intl_data(data.clone());
            }
            host.run("setup.js", setup).unwrap();
            let (before, start) = (host.rt.fuel_used(), std::time::Instant::now());
            if let Err(thrown) = host.run("work.js", work) {
                panic!("{work}: {}", host.describe(&thrown));
            }
            let units = host.rt.fuel_used() - before;
            start.elapsed().as_secs_f64() / units.max(1) as f64
        })
        .fold(f64::INFINITY, f64::min)
}

/// A loop's unit.
fn loop_unit() -> f64 {
    time_per_unit("", "var x; for (var i = 0; i < 2000000; i++) x = i + 1;")
}

/// Each case's unit is within four times a loop's.
fn assert_charged(cases: &[(&str, &str)]) {
    assert_charged_with(None, cases)
}

/// [`assert_charged`] in a runtime that reads `data`.
fn assert_charged_with(data: Option<&Arc<Data>>, cases: &[(&str, &str)]) {
    let plain = loop_unit();
    let mut slow = Vec::new();
    for (setup, work) in cases {
        let unit = time_per_unit_with(data, setup, work);
        println!("{work}: {:.2} times a loop's", unit / plain);
        if unit > 4.0 * plain {
            slow.push(format!(
                "{setup} {work}: {:.1} times a loop's",
                unit / plain
            ));
        }
    }
    assert!(slow.is_empty(), "{slow:#?}");
}

#[test]
fn a_comparison_of_long_strings_is_charged_as_it_runs() {
    assert_charged(&[
        (
            "var a = 'a' + '\\u0316\\u0301'.repeat(1 << 13), b = a + 'b';",
            "a.localeCompare(b);",
        ),
        (
            "var c = new Intl.Collator('en'); var a = 'a' + '\\u0301'.repeat(1 << 14), b = a + 'b';",
            "c.compare(a, b);",
        ),
        (
            "var c = new Intl.Collator('en', { numeric: true }); var a = '1'.repeat(1 << 14), b = a + '2';",
            "c.compare(a, b);",
        ),
        (
            "var c = new Intl.Collator('cs'); var a = 'c'.repeat(1 << 14), b = a + 'h';",
            "c.compare(a, b);",
        ),
        (
            "var a = 'a'.repeat(1 << 16), b = a + 'b';",
            "a.localeCompare(b);",
        ),
    ]);
}

#[test]
fn a_comparison_of_long_runs_of_non_starters_is_charged_as_it_runs() {
    // Tibetan vowel signs decompose to non-starters that begin contractions.
    let pair = |mark: &str| {
        format!(
            "var c = new Intl.Collator('en'); var a = 'a' + '{mark}'.repeat(1 << 14), b = a + 'b';"
        )
    };
    let cases: Vec<(String, &str)> = vec![
        (pair("\\u0f73"), "c.compare(a, b);"),
        (pair("\\u0f75"), "c.compare(a, b);"),
        (pair("\\u0f81"), "c.compare(a, b);"),
        (pair("\\u0f71"), "c.compare(a, b);"),
        (pair("\\u0f71\\u0f72"), "c.compare(a, b);"),
        (pair("\\u0344"), "c.compare(a, b);"),
        (pair("\\u0f73"), "a.localeCompare(b);"),
    ];
    let cases: Vec<(&str, &str)> = cases
        .iter()
        .map(|(setup, work)| (setup.as_str(), *work))
        .collect();
    assert_charged(&cases);
}

#[test]
fn negotiating_a_long_tag_is_charged_for_each_step() {
    let tag = "var tag = 'en-x-' + 'a-'.repeat(20000) + 'a';";
    let variants = "var parts = []; for (var i = 2000; i > 0; i--) parts.push((1679616 + i).toString(36)); var tag = 'en-' + parts.join('-');";
    let many = "var parts = []; for (var i = 40000; i > 0; i--) parts.push((1679616 + i).toString(36)); var tag = 'en-' + parts.join('-');";
    assert_charged(&[
        (tag, "Intl.NumberFormat.supportedLocalesOf(tag);"),
        (tag, "new Intl.Collator(tag);"),
        (variants, "Intl.NumberFormat.supportedLocalesOf(tag);"),
        (many, "new Intl.Locale(tag).language;"),
        (many, "new Intl.NumberFormat(tag).resolvedOptions().locale;"),
        (many, "Intl.getCanonicalLocales(tag);"),
        (
            many,
            "new Intl.DisplayNames('en', { type: 'language' }).of(tag);",
        ),
        (
            &many.replace("'en-'", "'en-u-'"),
            "Intl.getCanonicalLocales(tag);",
        ),
        (
            "var list = []; for (var i = 0; i < 20000; i++) list.push('en-x-' + i.toString(36));",
            "Intl.getCanonicalLocales(list);",
        ),
    ]);
}

#[test]
fn a_number_written_in_another_radix_is_charged_for_its_digits() {
    // Past about 24,900 hexadecimal digits a value has more digits than a decimal keeps.
    let nf = "var nf = new Intl.NumberFormat('en'), hex = '0x' + 'f'.repeat(40000), binary = '0b' + '1'.repeat(40000), octal = '0o' + '7'.repeat(40000), kept = '0x' + 'f'.repeat(24000);";
    assert_charged(&[
        (nf, "nf.format(hex);"),
        (nf, "nf.format(kept);"),
        (nf, "nf.format(binary);"),
        (nf, "nf.format(octal);"),
        (
            "var pr = new Intl.PluralRules('en'), hex = '0x' + 'f'.repeat(40000);",
            "pr.select(hex);",
        ),
    ]);
}

#[test]
fn segmenting_words_is_charged_as_it_runs() {
    let input = |text: &str| {
        format!("var s = new Intl.Segmenter('en', {{ granularity: 'word' }}), text = {text};")
    };
    let cases = [
        input("'hello world. '.repeat(1 << 14)"),
        input(
            "'\\u0e2a\\u0e27\\u0e31\\u0e2a\\u0e14\\u0e35\\u0e04\\u0e23\\u0e31\\u0e1a'.repeat(1 << 14)",
        ),
        input("'\\u6211\\u4eec\\u559c\\u6b22\\u5b66\\u4e60\\u4e2d\\u6587'.repeat(1 << 14)"),
        input("'\\u4e2d'.repeat(1 << 16)"),
        input("'\\u1780\\u17d2\\u1780'.repeat(1 << 14)"),
        input("'\\u1000\\u102c'.repeat(1 << 15)"),
    ];
    let cases: Vec<(&str, &str)> = cases
        .iter()
        .map(|setup| (setup.as_str(), "s.segment(text);"))
        .collect();
    assert_charged(&cases);
}

#[test]
#[cfg(all(feature = "intl-export", not(target_arch = "wasm32")))]
fn formats_made_from_a_blob_are_charged_for_the_data_they_load() {
    // A blob's data is read and deserialized at each load, where compiled data is not.
    let blob = luna_js::intl::export_blob(&["zh-CN".to_string()]).unwrap();
    let data = Arc::new(Data::from_blob(blob).unwrap());
    let made = |make: &str| format!("for (var i = 0; i < 200; i++) {make};");
    let cases = [
        made(
            "new Intl.DateTimeFormat(i % 2 ? 'zh-CN' : 'en', { dateStyle: 'full', timeStyle: 'long', timeZone: 'UTC' })",
        ),
        made(
            "new Intl.DateTimeFormat('zh-CN', { month: 'long', day: 'numeric' }).formatRange(0, 864e6)",
        ),
        made("new Intl.DisplayNames(i % 2 ? 'zh-CN' : 'en', { type: 'language' }).of('fr-CA')"),
        made("new Intl.DisplayNames('zh-CN', { type: 'currency' }).of('JPY')"),
        made("new Intl.Collator(i % 2 ? 'zh-CN' : 'en').compare('a', 'b')"),
        made("new Intl.ListFormat('zh-CN', { type: 'unit' }).format(['a', 'b'])"),
        made(
            "new Intl.NumberFormat('zh-CN', { notation: 'compact', compactDisplay: 'long' }).format(12345)",
        ),
        made(
            "new Intl.NumberFormat('zh-CN', { style: 'unit', unit: 'kilometer-per-hour', unitDisplay: 'long' }).format(5)",
        ),
        made(
            "new Intl.NumberFormat('en', { style: 'currency', currency: 'EUR', currencyDisplay: 'name' }).format(5)",
        ),
        made("new Intl.RelativeTimeFormat('zh-CN', { numeric: 'auto' }).format(-1, 'day')"),
        made(
            "new Intl.DurationFormat('zh-CN', { style: 'long' }).format({ hours: 1, minutes: 2 })",
        ),
        made("(1234.5).toLocaleString('zh-CN', { style: 'currency', currency: 'CNY' })"),
    ];
    let cases: Vec<(&str, &str)> = cases.iter().map(|work| ("", work.as_str())).collect();
    assert_charged_with(Some(&data), &cases);
}
