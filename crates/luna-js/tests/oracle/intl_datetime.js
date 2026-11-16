// Intl.DateTimeFormat: the option processing ECMA-402 12th edition specifies, compared with
// official QuickJS where its locale data and ICU4X's agree. Covered: the calendar, numbering
// system, time zone and styles resolvedOptions reports after the options and the extension
// keys ca, nu and hc, the kinds of the errors of options out of range, of the wrong type or
// in conflict, of bad time zones and dates, and the locales supportedLocalesOf keeps.
// Never compared: formatted text, and the components and hour cycle of the pattern each
// one's locale data chooses; the default time zone, which official QuickJS takes from the
// system and luna-js from its host; and where official QuickJS departs from ECMA-402's
// text, which luna-js follows: it keeps a time zone's case as given and takes a name no time
// zone has.

function kind(what, operation) {
    try {
        print(what + ": " + operation());
    } catch (error) {
        print(what + ": " + error.constructor.name);
    }
}

// The resolved options of a format in UTC unless the case names a zone.
function resolved(locale, options) {
    if (options.timeZone === undefined) options.timeZone = "UTC";
    var o = new Intl.DateTimeFormat(locale, options).resolvedOptions();
    var names = ["locale", "calendar", "numberingSystem", "timeZone", "dateStyle", "timeStyle"];
    var out = [];
    for (var i = 0; i < names.length; i++) out.push(names[i] + "=" + o[names[i]]);
    return out.join(",");
}

var cases = [
    ["en-US", {}],
    ["en-US", { timeZone: "UTC" }],
    ["en-US", { timeZone: "America/New_York" }],
    ["en-US", { timeZone: "+05:30" }],
    ["en-US", { timeZone: "-0800" }],
    ["ja-JP-u-ca-japanese", {}],
    ["en-u-ca-hebrew", {}],
    ["en", { calendar: "islamic-umalqura" }],
    ["en", { calendar: "persian", numberingSystem: "arabext" }],
    ["en-u-nu-thai", {}],
    ["en-u-nu-thai", { numberingSystem: "latn" }],
    ["zh-CN", { dateStyle: "full", timeStyle: "short" }],
    ["de", { dateStyle: "medium" }],
    ["en", { timeStyle: "long" }],
    ["en", { localeMatcher: "lookup" }],
    [["fr-CA", "en"], {}],
];
for (var i = 0; i < cases.length; i++) {
    kind("DateTimeFormat " + JSON.stringify(cases[i]), function () {
        return resolved(cases[i][0], cases[i][1]);
    });
}

kind("dateStyle with a component", function () { return new Intl.DateTimeFormat("en", { dateStyle: "short", year: "numeric" }); });
kind("timeStyle with timeZoneName", function () { return new Intl.DateTimeFormat("en", { timeStyle: "short", timeZoneName: "short" }); });
kind("dateStyle", function () { return new Intl.DateTimeFormat("en", { dateStyle: "huge" }); });
kind("hourCycle", function () { return new Intl.DateTimeFormat("en", { hourCycle: "h25" }); });
kind("month", function () { return new Intl.DateTimeFormat("en", { month: "tiny" }); });
kind("fractionalSecondDigits 4", function () { return new Intl.DateTimeFormat("en", { fractionalSecondDigits: 4 }); });
kind("fractionalSecondDigits 0", function () { return new Intl.DateTimeFormat("en", { fractionalSecondDigits: 0 }); });
kind("calendar not a type", function () { return new Intl.DateTimeFormat("en", { calendar: "a" }); });
kind("numberingSystem not a type", function () { return new Intl.DateTimeFormat("en", { numberingSystem: "a" }); });
kind("offset with seconds", function () { return new Intl.DateTimeFormat("en", { timeZone: "+05:30:00" }); });
kind("offset out of range", function () { return new Intl.DateTimeFormat("en", { timeZone: "+24:00" }); });
kind("null options", function () { return new Intl.DateTimeFormat("en", null); });
kind("call without new", function () { return Intl.DateTimeFormat("en").resolvedOptions().locale; });
kind("format NaN", function () { return new Intl.DateTimeFormat("en").format(NaN); });
kind("format past the range", function () { return new Intl.DateTimeFormat("en").format(8.64e15 + 1); });
kind("formatRange without an end", function () { return new Intl.DateTimeFormat("en").formatRange(0); });
kind("formatRange of NaN", function () { return new Intl.DateTimeFormat("en").formatRange(0, NaN); });
kind("formatToParts of a non-DateTimeFormat", function () {
    return Intl.DateTimeFormat.prototype.formatToParts.call({}, 0);
});
kind("format of a non-DateTimeFormat", function () {
    return Object.getOwnPropertyDescriptor(Intl.DateTimeFormat.prototype, "format").get.call({});
});
kind("toLocaleDateString with timeStyle", function () { return new Date(0).toLocaleDateString("en", { timeStyle: "short" }); });
kind("toLocaleTimeString with dateStyle", function () { return new Date(0).toLocaleTimeString("en", { dateStyle: "short" }); });
kind("toLocaleString of an invalid date", function () { return new Date(NaN).toLocaleString("en"); });
kind("supportedLocalesOf", function () {
    return Intl.DateTimeFormat.supportedLocalesOf(["en-US", "de", "zh-Hant-TW"]).join();
});

// ECMA-402's legacy constructor: DateTimeFormat called on one of its instances.
kind("legacy call", function () {
    var o = Object.create(Intl.DateTimeFormat.prototype);
    var r = Intl.DateTimeFormat.call(o, "de", { timeZone: "UTC" });
    var symbols = Object.getOwnPropertySymbols(o);
    return (r === o) + " " + symbols.length + " " + String(symbols[0]) + " " +
        Intl.DateTimeFormat.prototype.resolvedOptions.call(o).locale;
});
