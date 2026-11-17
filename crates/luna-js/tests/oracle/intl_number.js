// Intl.NumberFormat and Intl.PluralRules: the option processing ECMA-402 12th edition
// specifies, compared with official QuickJS where its locale data and ICU4X's agree.
// Covered: resolvedOptions after every option of NumberFormat and PluralRules (styles,
// currencies, units, notations, digits, rounding, grouping, signs), the kinds of the errors
// of options out of range or of the wrong type, and the locales supportedLocalesOf keeps.
// Never compared: formatted text, and the categories select chooses, which come from each
// one's locale data; and where official QuickJS departs from ECMA-402's text, which luna-js
// follows: it refuses a roundingIncrement other than 1 when the fraction digits are left to
// their defaults (ECMA-402 makes the maximum the minimum then), takes minimumFractionDigits
// above maximumFractionDigits, does not lower the case of a numberingSystem option before
// comparing it, leaves the significant digits out of resolvedOptions when no option gave
// them though they take part in the rounding (compact notation's default, a roundingPriority
// other than "auto"), reports the default fraction digits beside significant digits that
// alone decide the rounding, resolves PluralRules' roundingMode to "halfEven" and its
// significant digits to none, and unwraps a legacy-constructed NumberFormat in
// formatToParts too.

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

function nf(locale, options) { return new Intl.NumberFormat(locale, options); }

var cases = [
    {},
    { style: "percent" },
    { style: "currency", currency: "usd" },
    { style: "currency", currency: "JPY", currencyDisplay: "name", currencySign: "accounting" },
    { style: "currency", currency: "EUR", minimumFractionDigits: 0 },
    { style: "unit", unit: "kilometer-per-hour", unitDisplay: "long" },
    { notation: "compact", compactDisplay: "long", maximumFractionDigits: 1 },
    { notation: "engineering", minimumIntegerDigits: 3 },
    { minimumFractionDigits: 2 },
    { maximumFractionDigits: 1 },
    { minimumFractionDigits: 3, maximumFractionDigits: 5 },
    { maximumSignificantDigits: 4, maximumFractionDigits: 2, roundingPriority: "morePrecision" },
    { roundingIncrement: 5, minimumFractionDigits: 2, maximumFractionDigits: 2 },
    { roundingMode: "halfEven", trailingZeroDisplay: "stripIfInteger" },
    { useGrouping: false },
    { useGrouping: "always" },
    { useGrouping: "true" },
    { useGrouping: "" },
    { signDisplay: "exceptZero" },
    { numberingSystem: "arab" },
];
for (var i = 0; i < cases.length; i++) {
    kind("en " + JSON.stringify(cases[i]), function () { return keys(nf("en", cases[i]).resolvedOptions()); });
}
kind("de-u-nu-thai", function () { return keys(nf("de-u-nu-thai").resolvedOptions()); });
kind("de-u-nu-bogus", function () { return keys(nf("de-u-nu-bogus").resolvedOptions()); });
kind("ja-u-nu-hanidec with an option", function () { return keys(nf("ja-u-nu-hanidec", { numberingSystem: "latn" }).resolvedOptions()); });

var errors = [
    { style: "bogus" },
    { style: "currency" },
    { currency: "US" },
    { currency: "U$D" },
    { style: "unit" },
    { unit: "furlong" },
    { unit: "meter-per-furlong" },
    { unit: "METER" },
    { currencyDisplay: "full" },
    { unitDisplay: "wide" },
    { notation: "decimal" },
    { compactDisplay: "medium" },
    { minimumIntegerDigits: 0 },
    { minimumIntegerDigits: 22 },
    { minimumFractionDigits: 101 },
    { maximumFractionDigits: -1 },
    { minimumSignificantDigits: 0 },
    { maximumSignificantDigits: 22 },
    { minimumSignificantDigits: 5, maximumSignificantDigits: 2 },
    { roundingIncrement: 3 },
    { roundingIncrement: 5, maximumSignificantDigits: 2 },
    { roundingIncrement: 10, minimumFractionDigits: 1, maximumFractionDigits: 2 },
    { roundingMode: "up" },
    { roundingPriority: "most" },
    { trailingZeroDisplay: "strip" },
    { useGrouping: "sometimes" },
    { signDisplay: "maybe" },
    { localeMatcher: "fast" },
    { numberingSystem: "a" },
    { numberingSystem: "latn-" },
];
for (var j = 0; j < errors.length; j++) {
    kind("error " + JSON.stringify(errors[j]), function () { return keys(nf("en", errors[j]).resolvedOptions()); });
}
kind("null options", function () { return nf("en", null); });
kind("call", function () { return Intl.NumberFormat("en").resolvedOptions().locale; });
kind("format of a non-NumberFormat", function () { return Intl.NumberFormat.prototype.format; });
kind("formatRange without end", function () { return nf("en").formatRange(1); });
kind("formatRange of NaN", function () { return nf("en").formatRange(NaN, 1); });
kind("supportedLocalesOf", function () { return Intl.NumberFormat.supportedLocalesOf(["en-US", "de", "zh-Hans-CN", "fr-u-nu-arab"]).join(); });
kind("supportedLocalesOf matcher", function () { return Intl.NumberFormat.supportedLocalesOf("en", { localeMatcher: "lookup" }).join(); });
kind("supportedLocalesOf bad matcher", function () { return Intl.NumberFormat.supportedLocalesOf("en", { localeMatcher: "x" }); });
kind("supportedLocalesOf bad tag", function () { return Intl.NumberFormat.supportedLocalesOf("en_US"); });

var plurals = [{}, { type: "ordinal" }, { minimumFractionDigits: 1 }];
for (var k = 0; k < plurals.length; k++) {
    kind("plural " + JSON.stringify(plurals[k]), function () {
        var o = new Intl.PluralRules("en", plurals[k]).resolvedOptions();
        return [o.locale, o.type, o.minimumIntegerDigits, o.minimumFractionDigits, o.maximumFractionDigits, o.roundingIncrement, o.roundingPriority, o.trailingZeroDisplay].join();
    });
}
kind("plural bad type", function () { return new Intl.PluralRules("en", { type: "cardinals" }); });
kind("plural call", function () { return Intl.PluralRules("en"); });
kind("selectRange without end", function () { return new Intl.PluralRules("en").selectRange(1); });
kind("selectRange of NaN", function () { return new Intl.PluralRules("en").selectRange(1, NaN); });

// ECMA-402's legacy constructor: NumberFormat called on one of its instances.
kind("legacy call", function () {
    var o = Object.create(Intl.NumberFormat.prototype);
    var r = Intl.NumberFormat.call(o, "de");
    var symbols = Object.getOwnPropertySymbols(o);
    return (r === o) + " " + symbols.length + " " + String(symbols[0]) + " " +
        Intl.NumberFormat.prototype.resolvedOptions.call(o).locale;
});
kind("legacy call on a plain object", function () {
    return Intl.NumberFormat.call({}, "de").resolvedOptions().locale;
});

// A currency's digits are the default fraction digits in standard notation alone.
["standard", "compact", "engineering", "scientific"].forEach(function (notation) {
    kind("currency digits " + notation, function () {
        var o = nf("en-US", { style: "currency", currency: "JPY", notation: notation }).resolvedOptions();
        return o.minimumFractionDigits + "-" + o.maximumFractionDigits;
    });
});
