//! Intl's data: the compiled data of every locale, or a blob of some languages' data laid
//! over the compiled plural and decimal data, as a web build carries it. A runtime's
//! constructors format, negotiate and list what the data it was given holds.

#![cfg(all(feature = "intl-export", not(target_arch = "wasm32")))]

use std::sync::{Arc, OnceLock};

use luna_js::intl::{Data, export_blob};
use luna_js::testing::Host;

/// The blob of `en` and `zh-CN`, exported once.
fn en_and_zh() -> Arc<Data> {
    static BLOB: OnceLock<Vec<u8>> = OnceLock::new();
    let bytes = BLOB.get_or_init(|| export_blob(&["zh-CN".to_string()]).unwrap());
    Arc::new(Data::from_blob(bytes.clone()).unwrap())
}

/// What `source` prints in a runtime with `data`, or the compiled data when `None`.
fn printed(data: Option<Arc<Data>>, source: &str) -> String {
    let prelude = r#"
        function show(f) { try { print(String(f())); } catch (e) { print(e.constructor.name); } }
        var d = new Date(Date.UTC(2024, 2, 5, 14, 7, 9, 123));
    "#;
    let mut host = Host::new();
    if let Some(data) = data {
        host.rt.set_intl_data(data);
    }
    if let Err(thrown) = host.run("test.js", &format!("{prelude}{source}")) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// A program that makes and uses every constructor, and the locale methods, in `locale`.
fn every_constructor(locale: &str) -> String {
    format!(
        r#"
        var l = "{locale}";
        show(() => new Intl.NumberFormat(l).format(1234567.891));
        show(() => new Intl.NumberFormat(l, {{ style: "currency", currency: "EUR" }}).format(-1234.5));
        show(() => new Intl.NumberFormat(l, {{ style: "unit", unit: "kilometer", unitDisplay: "long" }}).format(12));
        show(() => new Intl.NumberFormat(l, {{ style: "percent" }}).format(0.25));
        show(() => new Intl.NumberFormat(l, {{ notation: "compact", compactDisplay: "long" }}).format(1234567));
        show(() => new Intl.PluralRules(l, {{ type: "ordinal" }}).select(2));
        show(() => ["b", "a", "ä", "z"].sort(new Intl.Collator(l).compare).join());
        show(() => new Intl.DateTimeFormat(l, {{ dateStyle: "full", timeStyle: "long", timeZone: "UTC" }}).format(d));
        show(() => new Intl.DateTimeFormat(l, {{ month: "long", day: "numeric", timeZone: "Asia/Shanghai" }}).formatRange(d, d.getTime() + 864e6));
        show(() => d.toLocaleString(l, {{ timeZone: "UTC" }}));
        show(() => new Intl.ListFormat(l, {{ type: "disjunction" }}).format(["a", "b", "c"]));
        show(() => new Intl.RelativeTimeFormat(l, {{ numeric: "auto" }}).format(-1, "day"));
        show(() => new Intl.DisplayNames(l, {{ type: "language" }}).of("fr-CA"));
        show(() => new Intl.DisplayNames(l, {{ type: "region" }}).of("JP"));
        show(() => new Intl.DisplayNames(l, {{ type: "script" }}).of("Hant"));
        show(() => new Intl.DisplayNames(l, {{ type: "currency" }}).of("JPY"));
        show(() => new Intl.DurationFormat(l, {{ style: "long" }}).format({{ hours: 1, minutes: 46, seconds: 40 }}));
        show(() => Array.from(new Intl.Segmenter(l, {{ granularity: "word" }}).segment("one two"), s => s.segment).join("|"));
        show(() => "I".toLocaleLowerCase(l) + "i".toLocaleUpperCase(l) + "a".localeCompare("b", l));
        show(() => new Intl.DateTimeFormat(l).resolvedOptions().locale);
        "#
    )
}

#[test]
fn a_blob_provider_serves_every_constructor_for_its_languages() {
    for locale in ["en", "zh-CN"] {
        let compiled = printed(None, &every_constructor(locale));
        let blob = printed(Some(en_and_zh()), &every_constructor(locale));
        assert_eq!(blob, compiled, "{locale}");
    }
    let source = r#"show(() => new Intl.DateTimeFormat("zh-CN", { dateStyle: "long", timeZone: "UTC" }).format(0));"#;
    assert_eq!(printed(Some(en_and_zh()), source), "1970年1月1日\n");
}

#[test]
fn a_locale_outside_the_blob_negotiates_down_to_a_language_it_has() {
    let source = r#"
        print(new Intl.DateTimeFormat(["fr-FR", "zh-CN"]).resolvedOptions().locale);
        print(new Intl.ListFormat("zh-Hans-CN").resolvedOptions().locale);
        print(new Intl.Collator("fr").resolvedOptions().locale);
        print(new Intl.DisplayNames("de", { type: "region" }).of("JP"));
    "#;
    assert_eq!(
        printed(Some(en_and_zh()), source),
        "zh-CN\nzh-Hans-CN\nen-US\nJapan\n"
    );
    assert_eq!(
        printed(None, source),
        "fr-FR\nzh-Hans-CN\nfr\nJapan\n",
        "every locale's compiled data"
    );
}

#[test]
fn a_region_the_blob_does_not_hold_is_not_available_though_its_language_is() {
    // The blob holds en and zh-CN: en-GB, en-AU and de-CH are none of them, zh-TW's script
    // differs; zh-Hans-CN and zh are zh-CN, en-US is en. supportedLocalesOf keeps a locale
    // whose prefix is available (ECMA-402's LookupSupportedLocales), so en-GB stays there,
    // and a format of it resolves to that prefix.
    let source = r#"
        print(Intl.DateTimeFormat.supportedLocalesOf(["en-GB", "en-AU", "de-CH", "zh-TW", "zh-Hans-CN", "zh", "en-US"]).join());
        var locales = ["en-GB", "zh-TW", "de-CH"];
        for (var i = 0; i < locales.length; i++) {
            var f = new Intl.DateTimeFormat(locales[i], { timeZone: "UTC" });
            print(f.resolvedOptions().locale, f.format(d));
        }
    "#;
    assert_eq!(
        printed(Some(en_and_zh()), source),
        "en-GB,en-AU,zh-TW,zh-Hans-CN,zh,en-US\nen 3/5/2024\nzh 2024/3/5\nen-US 3/5/2024\n"
    );
    let native = printed(None, source);
    assert!(
        native.starts_with("en-GB,en-AU,de-CH,zh-TW,zh-Hans-CN,zh,en-US\nen-GB 05/03/2024\n"),
        "{native}"
    );
}

#[test]
fn supported_locales_of_lists_only_the_blobs_languages() {
    let source = r#"
        var asked = ["en", "zh-CN", "fr", "de-AT", "ja"];
        var constructors = [Intl.Collator, Intl.DateTimeFormat, Intl.DisplayNames, Intl.DurationFormat, Intl.ListFormat, Intl.NumberFormat, Intl.PluralRules, Intl.RelativeTimeFormat, Intl.Segmenter];
        for (var i = 0; i < constructors.length; i++) print(constructors[i].supportedLocalesOf(asked).join());
    "#;
    assert_eq!(printed(Some(en_and_zh()), source), "en,zh-CN\n".repeat(9));
    assert_eq!(printed(None, source), "en,zh-CN,fr,de-AT,ja\n".repeat(9));
}

#[test]
fn plural_and_decimal_data_come_from_compiled_data_with_or_without_a_blob() {
    // Numbering systems and plural rules the blob's languages do not use themselves.
    let source = r#"
        print(new Intl.NumberFormat("zh-CN-u-nu-hanidec").format(1234.5));
        print(new Intl.NumberFormat("en", { minimumFractionDigits: 2 }).format(-1234.5));
        print(new Intl.NumberFormat("en-u-nu-thai").formatToParts(12).map(p => p.type + ":" + p.value).join());
        print(new Intl.PluralRules("en", { type: "ordinal" }).select(23), new Intl.PluralRules("zh-CN").select(1));
        print(new Intl.PluralRules("en").selectRange(1, 2));
    "#;
    let expected = "一,二三四.五\n-1,234.50\ninteger:๑๒\nfew other\nother\n";
    assert_eq!(printed(Some(en_and_zh()), source), expected);
    assert_eq!(printed(None, source), expected);
}

#[test]
fn without_a_blob_every_constructor_still_formats_in_en() {
    let printed = printed(None, &every_constructor("en"));
    assert!(
        !printed.lines().any(|line| line.ends_with("Error")),
        "{printed}"
    );
    assert!(
        printed.contains("1,234,567.891\n-€1,234.50\n12 kilometers\n"),
        "{printed}"
    );
    assert!(printed.ends_with("en\n"), "{printed}");
}
