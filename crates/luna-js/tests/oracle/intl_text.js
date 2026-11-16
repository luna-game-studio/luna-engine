// Intl.Collator, Intl.Segmenter and the locale methods of String: the option processing
// ECMA-402 12th edition specifies, compared with official QuickJS where its locale data and
// ICU4X's agree. Covered: resolvedOptions after every option of Collator and Segmenter
// (usage, sensitivity, ignorePunctuation, collation, numeric, caseFirst and the extension
// keys co, kn and kf; granularity), the kinds of the errors of options out of range or of
// the wrong type and of bad language tags, and the locales supportedLocalesOf keeps.
// Never compared: the order of strings, segment boundaries and case mappings, which come
// from each one's locale data; and where official QuickJS departs from ECMA-402's text,
// which luna-js follows: it leaves numeric and caseFirst out of resolvedOptions unless an
// option or the locale's extension gave them, takes every locale as one it has data for,
// and keeps a Unicode extension the Segmenter has no relevant key for.

function kind(what, operation) {
    try {
        print(what + ": " + operation());
    } catch (error) {
        print(what + ": " + error.constructor.name);
    }
}

function keys(o) {
    var out = [];
    for (var k in o) out.push(k + "=" + o[k]);
    return out.join(",");
}

// The resolved options of a collator; numeric and caseFirst only when `keyed` says the case
// gives them.
function collatorKeys(o, keyed) {
    var out = [], names = ["locale", "usage", "sensitivity", "ignorePunctuation", "collation"];
    if (keyed) names.push("numeric", "caseFirst");
    for (var i = 0; i < names.length; i++) out.push(names[i] + "=" + o[names[i]]);
    return out.join(",");
}

var collators = [
    ["en", {}],
    ["en", { usage: "search" }],
    ["en", { sensitivity: "base" }],
    ["en", { sensitivity: "accent", ignorePunctuation: true }],
    ["en", { sensitivity: "case", numeric: true, caseFirst: "upper" }, true],
    ["en", { caseFirst: "false", numeric: false }, true],
    ["en-u-kn", { caseFirst: "lower" }, true],
    ["en-u-kn-false", { caseFirst: "upper" }, true],
    ["en-u-kf-lower", { numeric: true }, true],
    ["en-u-kf-upper", { caseFirst: "upper", numeric: false }, true],
    ["de-u-co-phonebk", {}],
    ["de-u-co-phonebk", { collation: "phonebk" }],
    ["en-u-co-emoji", {}],
    ["en", { collation: "eor" }],
    ["en-u-co-standard", {}],
    ["en-u-co-search", {}],
    [["fr-CA", "en"], {}],
    ["en", { localeMatcher: "lookup" }],
];
for (var i = 0; i < collators.length; i++) {
    kind("Collator " + JSON.stringify(collators[i]), function () {
        var options = new Intl.Collator(collators[i][0], collators[i][1]).resolvedOptions();
        return collatorKeys(options, collators[i][2]);
    });
}

kind("sensitivity", function () { return new Intl.Collator("en", { sensitivity: "none" }); });
kind("usage", function () { return new Intl.Collator("en", { usage: "find" }); });
kind("caseFirst", function () { return new Intl.Collator("en", { caseFirst: "true" }); });
kind("collation not a type", function () { return new Intl.Collator("en", { collation: "x" }); });
kind("localeMatcher", function () { return new Intl.Collator("en", { localeMatcher: "near" }); });
kind("bad tag", function () { return new Intl.Collator("en-"); });
kind("null options", function () { return new Intl.Collator("en", null); });
kind("call without new", function () { return Intl.Collator("en").resolvedOptions().locale; });
kind("compare of a non-Collator", function () {
    return Object.getOwnPropertyDescriptor(Intl.Collator.prototype, "compare").get.call({});
});
kind("supportedLocalesOf", function () {
    return Intl.Collator.supportedLocalesOf(["en-US", "de", "zh-Hant-TW"]).join();
});

var segmenters = [
    ["en", undefined],
    ["fr", { granularity: "word" }],
    ["ja", { granularity: "sentence" }],
];
for (var i = 0; i < segmenters.length; i++) {
    kind("Segmenter " + JSON.stringify(segmenters[i]), function () {
        return keys(new Intl.Segmenter(segmenters[i][0], segmenters[i][1]).resolvedOptions());
    });
}
kind("granularity", function () { return new Intl.Segmenter("en", { granularity: "line" }); });
kind("null options", function () { return new Intl.Segmenter("en", null); });
kind("call without new", function () { return Intl.Segmenter("en"); });
kind("segment of a non-Segmenter", function () {
    return Intl.Segmenter.prototype.segment.call({}, "a");
});
kind("supportedLocalesOf", function () {
    return Intl.Segmenter.supportedLocalesOf(["en-US", "fr"]).join();
});

kind("localeCompare bad tag", function () { return "a".localeCompare("b", "en-"); });
kind("localeCompare bad option", function () {
    return "a".localeCompare("b", "en", { sensitivity: "none" });
});
kind("toLocaleUpperCase bad tag", function () { return "a".toLocaleUpperCase("en-"); });
kind("toLocaleLowerCase on null", function () {
    return String.prototype.toLocaleLowerCase.call(null);
});
