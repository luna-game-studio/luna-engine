// Language tags and Intl.Locale: what ECMA-402 12th edition leaves to the locale data an
// implementation has, compared where official QuickJS's data and ICU4X's agree. Covered:
// Intl.getCanonicalLocales' case, order, aliases and duplicates, the kinds of the errors of
// tags that are not structurally valid and of locale lists that hold what is not a string,
// Intl.Locale's components, keywords and options, and maximize and minimize. Never compared:
// formatted text, the lists of Intl.supportedValuesOf, which come from each one's data,
// and two departures of official QuickJS from ECMA-402, where luna-js follows ECMA-402: it
// leaves the keywords of a Unicode extension in the order given ("en-u-nu-thai-ca-gregory"),
// and keeps the deprecated language "iw", which CLDR's aliases replace with "he".

function kind(what, operation) {
    try {
        print(what + ": " + operation());
    } catch (error) {
        print(what + ": " + error.constructor.name);
    }
}

var tags = ["EN-us", "en-US", "cmn-Hans-CN", "in", "ji",
    "de-DD", "en-u-kn-true", "sgn-GR", "art-lojban", "zh-hak", "es-419", "sr-Latn-RS",
    "de-u-co-phonebk-ka-shifted", "en-t-ja-hira", "en-x-private", "und", "und-Latn",
    "en-u-ca-islamicc", "en-u-ks-primary", "en-u-ms-imperial", "mo", "en-US-u-va-posix",
    "zh-TW", "ja-JP-u-ca-japanese", "th-TH-u-nu-thai", "ar-EG-u-nu-latn", "aar", "heb"];
for (var i = 0; i < tags.length; i++) {
    kind(tags[i], function () { return Intl.getCanonicalLocales(tags[i]).join(); });
}
kind("list", function () { return Intl.getCanonicalLocales(["en-US", "EN-us", "de", "en-us", "fr"]).join(); });
kind("array-like", function () { return Intl.getCanonicalLocales({ length: 2, 0: "fr", 1: "FR" }).join(); });
kind("empty", function () { return Intl.getCanonicalLocales([]).length; });
kind("undefined", function () { return Intl.getCanonicalLocales().length; });

var invalid = ["", "x-private", "en_US", "en-US-fonipa-fonipa", "zh-cmn-Hans-CN", "en-a-x-a-y",
    "root", "i-klingon", "abcdefghi", "en-u-attr-ca-x", "en-0-a", "en-", "-en", "en--US",
    "en-t-a", "de-1996-1996", "en-Latn-Latn"];
for (var j = 0; j < invalid.length; j++) {
    kind("invalid " + JSON.stringify(invalid[j]), function () { return Intl.getCanonicalLocales(invalid[j]); });
}
kind("a number", function () { return Intl.getCanonicalLocales([5]); });
kind("null", function () { return Intl.getCanonicalLocales(null); });
kind("null element", function () { return Intl.getCanonicalLocales([null]); });
kind("supportedValuesOf", function () { return Intl.supportedValuesOf("bogus"); });

var l = new Intl.Locale("en-Latn-US-u-ca-gregory-co-phonebk-hc-h12-kf-upper-kn-nu-arab");
print([l.toString(), l.baseName, l.language, l.script, l.region, l.calendar, l.collation,
    l.hourCycle, l.caseFirst, l.numeric, l.numberingSystem].join("|"));
var bare = new Intl.Locale("fr");
print([bare.toString(), bare.script, bare.region, bare.calendar, bare.numeric].join("|"));
kind("options", function () { return new Intl.Locale("en-US-u-ca-gregory", { calendar: "buddhist", numeric: true, region: "GB", hourCycle: "h23", caseFirst: "lower" }).toString(); });
kind("language option", function () { return new Intl.Locale("en-Latn", { language: "sr", script: "Cyrl" }).toString(); });
kind("bad language", function () { return new Intl.Locale("en", { language: "abcd" }); });
kind("bad region", function () { return new Intl.Locale("en", { region: "1" }); });
kind("bad script", function () { return new Intl.Locale("en", { script: "La" }); });
kind("bad calendar", function () { return new Intl.Locale("en", { calendar: "x" }); });
kind("bad hourCycle", function () { return new Intl.Locale("en", { hourCycle: "h25" }); });
kind("numeric string", function () { return new Intl.Locale("en", { numeric: "false" }).numeric; });
kind("numeric 0", function () { return new Intl.Locale("en", { numeric: 0 }).toString(); });
kind("a number tag", function () { return new Intl.Locale(5); });
kind("no new", function () { return Intl.Locale("en"); });
kind("null options", function () { return new Intl.Locale("en", null); });
kind("a Locale tag", function () { return new Intl.Locale(new Intl.Locale("de-u-co-phonebk"), { collation: "emoji" }).toString(); });
kind("getter on prototype", function () { return Intl.Locale.prototype.language; });

var maxmin = ["zh-CN", "zh-Hans-CN", "zh-TW", "en", "en-Latn-US", "und", "sr", "sr-Cyrl-RS",
    "en-u-ca-gregory", "ja", "de-CH", "pt-BR", "und-Hant"];
for (var k = 0; k < maxmin.length; k++) {
    var locale = new Intl.Locale(maxmin[k]);
    print(maxmin[k] + ": " + locale.maximize() + " " + locale.minimize());
}
