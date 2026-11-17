//! `Intl`, language tags, locale negotiation and `Intl.Locale`. The expected output of a
//! script is what Node 24 prints for it, where its locale data and ICU4X's agree.

use luna_js::testing::Host;

#[test]
#[cfg_attr(feature = "intl", ignore = "runs without the feature intl")]
fn intl_is_absent_without_the_intl_feature() {
    let mut host = Host::new();
    let source = "print(typeof Intl, (1234.5).toLocaleString(), (12n).toLocaleString(), 'ä'.localeCompare('z'), 'a'.localeCompare('b'), 'istanbul'.toLocaleUpperCase('tr'), 'ΑΣ'.toLocaleLowerCase())";
    host.run("test.js", source).unwrap();
    assert_eq!(host.take_output(), "undefined 1234.5 12 1 -1 ISTANBUL ας\n");
}

#[cfg(feature = "intl")]
mod with_intl {

    use luna_js::embed::Host as Embedder;
    use luna_js::intl::locale::{Locale, canonical};
    use luna_js::intl::negotiate::{self, Matched};
    use luna_js::testing::Host;

    /// An embedder that answers `locale` as the default locale.
    struct Speaks(&'static str);

    impl Embedder for Speaks {
        fn default_locale(&mut self) -> String {
            self.0.to_string()
        }
    }

    /// What `source` prints, with `show(f)` printing what `f` returns or the kind of what it
    /// throws; fails on an exception that escapes.
    fn printed_in(locale: &'static str, source: &str) -> String {
        let mut host = Host::new();
        host.rt.set_host(Box::new(Speaks(locale)));
        let show = "function show(f) { try { print(String(f())); } catch (e) { print(e.constructor.name); } }\n";
        if let Err(thrown) = host.run("test.js", &format!("{show}{source}")) {
            panic!("{}", host.describe(&thrown));
        }
        host.take_output()
    }

    fn printed(source: &str) -> String {
        printed_in("en-US", source)
    }

    fn locale(tag: &str) -> Locale {
        canonical(tag).unwrap()
    }

    #[test]
    fn get_canonical_locales_canonicalizes_case_order_and_aliases() {
        let source = r#"
            show(function () { return Intl.getCanonicalLocales(["EN-us", "cmn-Hans-CN", "en-u-nu-thai-ca-gregory", "iw", "de-DD", "en-u-kn-true", "sgn-GR", "art-lojban"]).join(" "); });
            show(function () { return Intl.getCanonicalLocales("en-u-ks-primary-ms-imperial-ca-islamicc").join(); });
            show(function () { return Intl.getCanonicalLocales(new Intl.Locale("en-us")).join(); });
            show(function () { return Intl.getCanonicalLocales().length; });
        "#;
        assert_eq!(
            printed(source),
            "en-US zh-Hans-CN en-u-ca-gregory-nu-thai he de-DE en-u-kn gss jbo\nen-u-ca-islamic-civil-ks-level1-ms-uksystem\nen-US\n0\n"
        );
    }

    #[test]
    fn a_transformed_extensions_deprecated_value_takes_its_preferred_one() {
        let source = r#"print(Intl.getCanonicalLocales(["und-Latn-t-und-hani-m0-names", "DE-T-M0-DIN-K0-QWERTZ", "en-t-iw"]).join(" "));"#;
        assert_eq!(
            printed(source),
            "und-Latn-t-und-hani-m0-prprname de-t-k0-qwertz-m0-din en-t-he\n"
        );
    }

    #[test]
    fn a_tag_that_does_not_parse_throws_a_range_error() {
        let source = r#"
            show(function () { return Intl.getCanonicalLocales("x-private"); });
            show(function () { return Intl.getCanonicalLocales("en_US"); });
            show(function () { return Intl.getCanonicalLocales("en-US-fonipa-fonipa"); });
            show(function () { return Intl.getCanonicalLocales("zh-cmn-Hans-CN"); });
            show(function () { return Intl.getCanonicalLocales("en-é"); });
            show(function () { return Intl.getCanonicalLocales(["en", 5]); });
            show(function () { return Intl.getCanonicalLocales([null]); });
            show(function () { return Intl.getCanonicalLocales(null); });
        "#;
        assert_eq!(
            printed(source),
            "RangeError\nRangeError\nRangeError\nRangeError\nRangeError\nTypeError\nTypeError\nTypeError\n"
        );
    }

    #[test]
    fn a_duplicate_tag_appears_once_in_the_canonical_list() {
        let source = r#"
            show(function () { return Intl.getCanonicalLocales(["en-US", "en-us", "EN-US", "de", "en-US"]).join(); });
            show(function () { return Intl.getCanonicalLocales({ length: 3, 0: "fr", 2: "FR" }).join(); });
        "#;
        assert_eq!(printed(source), "en-US,de\nfr\n");
    }

    #[test]
    fn supported_values_of_currency_lists_the_codes_with_names() {
        let source = r#"
            var list = Intl.supportedValuesOf("currency"), names = new Intl.DisplayNames("en", { type: "currency", fallback: "none" }), named = true;
            for (var i = 0; i < list.length; i++) if (names.of(list[i]) === undefined) named = false;
            var all = "," + list.join() + ",";
            print(list.length > 150, named, all.indexOf(",USD,") >= 0, all.indexOf(",EUR,") >= 0, all.indexOf(",CNY,") >= 0, all.indexOf(",XXX,") >= 0);
        "#;
        assert_eq!(printed(source), "true true true true true false\n");
    }

    #[test]
    fn supported_values_of_lists_each_key_sorted_and_without_duplicates() {
        let source = r#"
            var keys = ["calendar", "collation", "currency", "numberingSystem", "timeZone", "unit"];
            for (var i = 0; i < keys.length; i++) {
                var list = Intl.supportedValuesOf(keys[i]), sorted = true;
                for (var j = 1; j < list.length; j++) if (!(list[j - 1] < list[j])) sorted = false;
                print(keys[i], sorted);
            }
            show(function () { return Intl.supportedValuesOf("calendar").join(); });
            show(function () { return Intl.supportedValuesOf("unit").length; });
            show(function () { return Intl.supportedValuesOf("bogus"); });
        "#;
        let expected = "calendar true\ncollation true\ncurrency true\nnumberingSystem true\ntimeZone true\nunit true\n\
            buddhist,chinese,coptic,dangi,ethioaa,ethiopic,gregory,hebrew,indian,islamic-civil,islamic-tbla,islamic-umalqura,iso8601,japanese,persian,roc\n45\nRangeError\n";
        assert_eq!(printed(source), expected);
    }

    #[test]
    fn lookup_matcher_falls_back_through_the_parent_chain() {
        let zh = |found: &Locale| found.to_string() == "zh";
        let default = locale("en");
        let matched = negotiate::lookup(&zh, &[locale("zh-CN")], &default);
        assert_eq!(
            matched,
            Matched {
                locale: locale("zh"),
                extension: None
            }
        );
        // A singleton left at the end is cut with the subtag after it.
        let matched = negotiate::lookup(&zh, &[locale("zh-x-private")], &default);
        assert_eq!(matched.locale, locale("zh"));
        // The Unicode extension of the locale requested is kept beside what was found.
        let matched = negotiate::lookup(
            &zh,
            &[locale("fr"), locale("zh-Hans-CN-u-nu-hanidec")],
            &default,
        );
        assert_eq!(matched.locale, locale("zh"));
        assert_eq!(matched.extension.unwrap().to_string(), "u-nu-hanidec");
        // Nothing available: the default.
        assert_eq!(
            negotiate::lookup(&zh, &[locale("de")], &default).locale,
            default
        );
    }

    #[test]
    fn best_fit_matcher_returns_a_supported_locale_or_the_default() {
        let default = locale("en-US");
        let compiled = luna_js::intl::Data::compiled();
        let data = |l: &Locale| compiled.available(l);
        let found = negotiate::best_fit(&data, &[locale("tlh"), locale("de-CH")], &default);
        assert_eq!(found.locale, locale("de-CH"));
        let found = negotiate::best_fit(&data, &[locale("zxx"), locale("tlh")], &default);
        assert_eq!(found.locale, default);
        assert!(compiled.available(&locale("zh-Hans-CN")));
        assert!(!compiled.available(&locale("und")));
        assert!(!compiled.available(&locale("zxx")));
    }

    #[test]
    fn a_region_of_private_use_or_a_grouping_has_no_data_of_its_own() {
        let compiled = luna_js::intl::Data::compiled();
        for tag in ["en-ZZ", "en-XA", "en-QO", "en-AA", "en-EU", "en-UN"] {
            assert!(!compiled.available(&locale(tag)), "{tag}");
        }
        for tag in ["en-GB", "es-419", "en-001", "zh-Hant-HK"] {
            assert!(compiled.available(&locale(tag)), "{tag}");
        }
        let source = "print(new Intl.NumberFormat('en-ZZ').resolvedOptions().locale, Intl.NumberFormat.supportedLocalesOf(['en-ZZ', 'xx-ZZ']).join());";
        assert_eq!(printed(source), "en en-ZZ\n");
    }

    #[test]
    fn unicode_extension_keys_survive_negotiation_only_when_the_service_supports_them() {
        let compiled = luna_js::intl::Data::compiled();
        let data = |l: &Locale| compiled.available(l);
        let values = |key: &str, _: &Locale| -> Vec<String> {
            match key {
                "nu" => vec![
                    "latn".to_string(),
                    "arab".to_string(),
                    "hanidec".to_string(),
                ],
                "kn" => vec!["false".to_string(), "true".to_string()],
                _ => Vec::new(),
            }
        };
        let default = locale("en-US");
        let requested = [locale("de-u-nu-hanidec-ca-buddhist-kn-co-phonebk")];
        let resolved = negotiate::resolve(
            &data,
            &requested,
            "best fit",
            &["nu", "kn"],
            &[],
            &values,
            &default,
        );
        assert_eq!(resolved.locale.to_string(), "de-u-kn-nu-hanidec");
        assert_eq!(resolved.data_locale.to_string(), "de");
        assert_eq!(resolved.value("nu"), "hanidec");
        assert_eq!(resolved.value("kn"), "true");
        // A value the service lacks is dropped; an option that differs replaces the keyword.
        let requested = [locale("de-u-nu-thai")];
        let options = [("nu", Some("arab".to_string()))];
        let resolved = negotiate::resolve(
            &data,
            &requested,
            "lookup",
            &["nu"],
            &options,
            &values,
            &default,
        );
        assert_eq!(resolved.locale.to_string(), "de");
        assert_eq!(resolved.value("nu"), "arab");
        // An option equal to the keyword keeps the keyword.
        let requested = [locale("de-u-nu-arab")];
        let resolved = negotiate::resolve(
            &data,
            &requested,
            "lookup",
            &["nu"],
            &options,
            &values,
            &default,
        );
        assert_eq!(resolved.locale.to_string(), "de-u-nu-arab");
    }

    #[test]
    fn get_option_reads_once_coerces_and_rejects_values_outside_the_list() {
        let source = r#"
            var reads = 0;
            var options = { get hourCycle() { reads++; return { toString: function () { return "h23"; } }; } };
            show(function () { return new Intl.Locale("en", options).hourCycle + " " + reads; });
            show(function () { return new Intl.Locale("en", { hourCycle: "h25" }); });
            show(function () { return new Intl.Locale("en", { caseFirst: "UPPER" }); });
            show(function () { return new Intl.Locale("en", { numeric: "false" }).numeric; });
            show(function () { return new Intl.Locale("en", { numeric: 0 }).toString(); });
            show(function () { return new Intl.Locale("en", { calendar: "x" }); });
            show(function () { return new Intl.Locale("en", { calendar: "gregory-x" }); });
            show(function () { return new Intl.Locale("en", "ignored").toString(); });
            show(function () { return new Intl.Locale("en", null); });
        "#;
        assert_eq!(
            printed(source),
            "h23 1\nRangeError\nRangeError\ntrue\nen-u-kn-false\nRangeError\nRangeError\nen\nTypeError\n"
        );
    }

    #[test]
    fn get_number_option_rejects_nan_and_values_out_of_range() {
        let mut host = Host::new();
        let source = "var options = { a: '3.7', b: NaN, c: 22, d: -1, e: undefined };";
        host.run("options.js", source).unwrap();
        let rt = &mut host.rt;
        let (global, key) = (rt.global(), rt.name("options"));
        let options = rt.get(&global, key.atom(), &global.clone().into()).unwrap();
        let options = Some(options.to_ref().unwrap());
        let get = |rt: &mut luna_js::Runtime, name| {
            luna_js::intl::options::get_number(rt, &options, name, 0, 21, Some(5))
        };
        assert_eq!(get(rt, "a").unwrap(), Some(3));
        assert_eq!(get(rt, "e").unwrap(), Some(5));
        for name in ["b", "c", "d"] {
            assert!(get(rt, name).is_err(), "{name}");
        }
    }

    #[test]
    fn intl_locale_reads_every_component_and_keyword() {
        let source = r#"
            var l = new Intl.Locale("en-Latn-US-u-ca-gregory-co-phonebk-hc-h12-kf-upper-kn-nu-arab");
            print([l.toString(), l.baseName, l.language, l.script, l.region, l.calendar, l.collation, l.hourCycle, l.caseFirst, l.numeric, l.numberingSystem].join("|"));
            var bare = new Intl.Locale("fr");
            print([bare.script, bare.region, bare.calendar, bare.numeric, bare.numberingSystem].join("|"));
            print(Object.prototype.toString.call(bare), typeof Intl.Locale.prototype.maximize);
            show(function () { return Intl.Locale(); });
            show(function () { return new Intl.Locale(5); });
            show(function () { return Intl.Locale.prototype.language; });
        "#;
        assert_eq!(
            printed(source),
            "en-Latn-US-u-ca-gregory-co-phonebk-hc-h12-kf-upper-kn-nu-arab|en-Latn-US|en|Latn|US|gregory|phonebk|h12|upper|true|arab\n\
             |||false|\n[object Intl.Locale] function\nTypeError\nTypeError\nTypeError\n"
        );
    }

    #[test]
    fn intl_locale_options_override_the_tags_keywords() {
        let source = r#"
            show(function () { return new Intl.Locale("en-US-u-ca-gregory", { calendar: "buddhist", numeric: true, region: "GB", hourCycle: "h23", caseFirst: "lower" }).toString(); });
            show(function () { return new Intl.Locale("en-Latn", { language: "sr", script: "Cyrl" }).toString(); });
            show(function () { return new Intl.Locale("en", { language: "abcd" }); });
            show(function () { return new Intl.Locale("en", { region: "1" }); });
            show(function () { return new Intl.Locale(new Intl.Locale("de-u-co-phonebk"), { collation: "emoji" }).toString(); });
        "#;
        assert_eq!(
            printed(source),
            "en-GB-u-ca-buddhist-hc-h23-kf-lower-kn\nsr-Cyrl\nRangeError\nRangeError\nde-u-co-emoji\n"
        );
    }

    #[test]
    fn maximize_adds_likely_subtags_and_minimize_removes_them() {
        let source = r#"
            print([new Intl.Locale("zh-CN").maximize(), new Intl.Locale("zh-Hans-CN").minimize(), new Intl.Locale("en").maximize(), new Intl.Locale("en-Latn-US").minimize(), new Intl.Locale("und").maximize(), new Intl.Locale("en-u-ca-gregory").maximize()].join(" "));
        "#;
        assert_eq!(
            printed(source),
            "zh-Hans-CN zh en-Latn-US en en-Latn-US en-Latn-US-u-ca-gregory\n"
        );
    }

    #[test]
    fn the_default_locale_is_the_hosts() {
        let mut host = Host::new();
        host.rt.set_host(Box::new(Speaks("zh-CN")));
        assert_eq!(host.rt.default_locale().to_string(), "zh-CN");
        // A default the data lacks falls back along its prefixes, else to `en`.
        host.rt.set_host(Box::new(Speaks("de-CH-u-nu-thai")));
        assert_eq!(host.rt.default_locale().to_string(), "de-CH");
        host.rt.set_host(Box::new(Speaks("zxx")));
        assert_eq!(host.rt.default_locale().to_string(), "en");
        host.rt.set_host(Box::new(Speaks("not a tag")));
        assert_eq!(host.rt.default_locale().to_string(), "en");
    }
}
