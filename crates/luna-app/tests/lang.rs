//! Language tags: how a file, a list or a key names a language, and which listed language a
//! tag someone asks for reaches.

use luna_app::lang::{chain, resolve, spelling};

#[test]
fn zh_cn_is_the_spelling_of_simplified_chinese_and_zh_hans_names_it() {
    assert_eq!(spelling("zh-CN").unwrap(), "zh-CN");
    for tag in ["zh-Hans", "zh", "zh-hans", "zh_CN", "zh-Hans-CN", "zh-cn"] {
        assert_eq!(spelling(tag).unwrap(), "zh-CN", "{tag}");
    }
    for tag in ["en", "en-GB", "fr", "pt-BR", "sr-Latn"] {
        assert_eq!(
            spelling(tag).unwrap(),
            tag,
            "other languages keep their tag"
        );
    }
}

#[test]
fn zh_tw_is_the_spelling_of_traditional_chinese_and_zh_hk_is_a_language_of_its_own() {
    for tag in ["zh-TW", "zh-Hant", "zh-hant", "zh_TW", "zh-Hant-TW"] {
        assert_eq!(spelling(tag).unwrap(), "zh-TW", "{tag}");
    }
    for tag in ["zh-HK", "zh-Hant-HK", "zh_HK"] {
        assert_eq!(spelling(tag).unwrap(), "zh-HK", "{tag}");
    }
    assert_eq!(spelling("zh-Hans-SG").unwrap(), "zh-SG");
    assert_eq!(
        spelling("zh-Hans-HK").unwrap(),
        "zh-Hans-HK",
        "a script the region does not imply is kept"
    );
}

#[test]
fn zh_zh_hans_zh_sg_and_zh_hans_cn_resolve_to_zh_cn() {
    for tag in [
        "zh",
        "zh-Hans",
        "zh-SG",
        "zh-Hans-CN",
        "zh-CN",
        "zh-Hans-TW",
    ] {
        assert_eq!(chain(tag, &["en", "zh-CN"]).unwrap(), ["zh-CN"], "{tag}");
        assert_eq!(
            resolve(tag, &["en", "zh-CN", "zh-TW"]).unwrap(),
            "zh-CN",
            "{tag}"
        );
    }
    // The same region first, then the language's likely region.
    let listed = ["en", "zh-SG", "zh-CN"];
    assert_eq!(chain("zh-SG", &listed).unwrap(), ["zh-SG", "zh-CN"]);
    assert_eq!(chain("zh", &listed).unwrap(), ["zh-CN", "zh-SG"]);
}

#[test]
fn zh_tw_zh_hk_and_zh_hant_do_not_resolve_to_zh_cn() {
    for tag in ["zh-TW", "zh-HK", "zh-Hant", "zh-MO"] {
        assert!(chain(tag, &["en", "zh-CN"]).unwrap().is_empty(), "{tag}");
        assert_eq!(resolve(tag, &["en", "zh-CN"]).unwrap(), "en", "{tag}");
        assert_eq!(
            resolve(tag, &["en", "zh-CN", "zh-TW"]).unwrap(),
            "zh-TW",
            "{tag}"
        );
    }
    let listed = ["en", "zh-CN", "zh-TW", "zh-HK"];
    assert_eq!(chain("zh-HK", &listed).unwrap(), ["zh-HK", "zh-TW"]);
}
