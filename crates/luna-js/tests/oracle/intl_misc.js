// Intl.ListFormat, Intl.RelativeTimeFormat, Intl.DisplayNames and Intl.DurationFormat: the
// option processing ECMA-402 12th edition specifies, compared with official QuickJS where its
// locale data and ICU4X's agree. Covered: resolvedOptions after each one's options (type,
// style, numeric, numberingSystem, fallback, languageDisplay, every unit's style and display
// and fractionalDigits), the kinds of the errors of options out of range or of the wrong type,
// of ill-formed codes and durations and of bad language tags, and the locales
// supportedLocalesOf keeps. Never compared: the formatted text, which comes from each one's
// locale data; and where official QuickJS departs from ECMA-402's text, which luna-js
// follows: it takes a script code of any length, and formats a duration given as a string.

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

var lists = [
    ["en", undefined],
    ["de", { type: "disjunction" }],
    ["en-US", { type: "unit", style: "narrow" }],
    ["fr", { style: "short" }],
];
for (var i = 0; i < lists.length; i++) {
    kind("ListFormat " + JSON.stringify(lists[i]), function () {
        return keys(new Intl.ListFormat(lists[i][0], lists[i][1]).resolvedOptions());
    });
}
kind("list type", function () { return new Intl.ListFormat("en", { type: "and" }); });
kind("list style", function () { return new Intl.ListFormat("en", { style: "wide" }); });
kind("list null options", function () { return new Intl.ListFormat("en", null); });
kind("list call without new", function () { return Intl.ListFormat("en"); });
kind("list of a number", function () { return new Intl.ListFormat("en").format(["a", 1]); });
kind("list of a non-ListFormat", function () {
    return Intl.ListFormat.prototype.format.call({}, []);
});
kind("list supportedLocalesOf", function () {
    return Intl.ListFormat.supportedLocalesOf(["en-US", "de"]).join();
});

var relatives = [
    ["en", undefined],
    ["en", { numeric: "auto", style: "narrow" }],
    ["de", { style: "short" }],
    ["en-u-nu-arab", {}],
    ["en", { numberingSystem: "thai" }],
    ["en-u-nu-arab", { numberingSystem: "latn" }],
];
for (var i = 0; i < relatives.length; i++) {
    kind("RelativeTimeFormat " + JSON.stringify(relatives[i]), function () {
        return keys(new Intl.RelativeTimeFormat(relatives[i][0], relatives[i][1]).resolvedOptions());
    });
}
kind("relative style", function () { return new Intl.RelativeTimeFormat("en", { style: "x" }); });
kind("relative numeric", function () {
    return new Intl.RelativeTimeFormat("en", { numeric: "never" });
});
kind("relative numberingSystem", function () {
    return new Intl.RelativeTimeFormat("en", { numberingSystem: "a" });
});
kind("relative unit", function () { return new Intl.RelativeTimeFormat("en").format(1, "decade"); });
kind("relative NaN", function () { return new Intl.RelativeTimeFormat("en").format(NaN, "day"); });
kind("relative call without new", function () { return Intl.RelativeTimeFormat("en"); });
kind("relative supportedLocalesOf", function () {
    return Intl.RelativeTimeFormat.supportedLocalesOf(["en-US", "fr"]).join();
});

var names = [
    ["en", { type: "language" }],
    ["en", { type: "region", style: "short", fallback: "none" }],
    ["de", { type: "script", style: "narrow" }],
    ["en", { type: "currency" }],
    ["en", { type: "language", languageDisplay: "standard" }],
];
for (var i = 0; i < names.length; i++) {
    kind("DisplayNames " + JSON.stringify(names[i]), function () {
        return keys(new Intl.DisplayNames(names[i][0], names[i][1]).resolvedOptions());
    });
}
kind("names without options", function () { return new Intl.DisplayNames("en"); });
kind("names without type", function () { return new Intl.DisplayNames("en", {}); });
kind("names type", function () { return new Intl.DisplayNames("en", { type: "unit" }); });
kind("names fallback", function () {
    return new Intl.DisplayNames("en", { type: "region", fallback: "never" });
});
var codes = [
    ["region", "A"],
    ["region", "1234"],
    ["currency", "EU"],
    ["language", "en_US"],
    ["language", "en-u-ca-gregory"],
    ["region", "xq"],
];
for (var i = 0; i < codes.length; i++) {
    kind("names of " + JSON.stringify(codes[i]), function () {
        var names = new Intl.DisplayNames("en", { type: codes[i][0], fallback: "none" });
        return String(names.of(codes[i][1]));
    });
}
kind("names call without new", function () {
    return Intl.DisplayNames("en", { type: "region" });
});
kind("names supportedLocalesOf", function () {
    return Intl.DisplayNames.supportedLocalesOf(["en-US", "ja"]).join();
});

var durations = [
    ["en", undefined],
    ["en", { style: "digital" }],
    ["en", { style: "long", hours: "numeric" }],
    ["en", { style: "narrow", seconds: "numeric", fractionalDigits: 3 }],
    ["en", { minutes: "2-digit", millisecondsDisplay: "always" }],
    ["en", { style: "digital", daysDisplay: "always", hoursDisplay: "auto" }],
];
for (var i = 0; i < durations.length; i++) {
    kind("DurationFormat " + JSON.stringify(durations[i]), function () {
        return keys(new Intl.DurationFormat(durations[i][0], durations[i][1]).resolvedOptions());
    });
}
kind("duration style", function () { return new Intl.DurationFormat("en", { style: "wide" }); });
kind("duration hours long after numeric", function () {
    return new Intl.DurationFormat("en", { minutes: "numeric", seconds: "long" });
});
kind("duration fractional always", function () {
    return new Intl.DurationFormat("en", { milliseconds: "numeric", millisecondsDisplay: "always" });
});
kind("duration fractionalDigits", function () {
    return new Intl.DurationFormat("en", { fractionalDigits: 10 });
});
kind("duration mixed signs", function () {
    return new Intl.DurationFormat("en").format({ hours: 1, minutes: -1 });
});
kind("duration fraction", function () {
    return new Intl.DurationFormat("en").format({ hours: 1.5 });
});
kind("duration empty", function () { return new Intl.DurationFormat("en").format({}); });
kind("duration number", function () { return new Intl.DurationFormat("en").format(1); });
kind("duration too many years", function () {
    return new Intl.DurationFormat("en").format({ years: 4294967296 });
});
kind("duration call without new", function () { return Intl.DurationFormat("en"); });
kind("duration supportedLocalesOf", function () {
    return Intl.DurationFormat.supportedLocalesOf(["en-US", "fr"]).join();
});
kind("relative time options a primitive", function () {
    return keys(new Intl.RelativeTimeFormat("en", true).resolvedOptions());
});
kind("relative time options null", function () { return new Intl.RelativeTimeFormat("en", null); });
kind("display names prototype read first", function () {
    var target = new Proxy(function () {}, {
        get: function (t, key) { if (key === "prototype") throw new SyntaxError(); return t[key]; },
    });
    return Reflect.construct(Intl.DisplayNames, [], target);
});
