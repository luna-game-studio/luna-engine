// Matches over a corpus of patterns, each with and without Unicode mode where the pattern
// allows both: every match a global search finds, with its index, its captures, its named
// groups and lastIndex after it; and what replace, split, match, matchAll and search give
// over the same patterns. Strings are printed as code units, so that lone surrogates and
// characters outside the basic plane show as they are.
//
// Never compared: patterns where official QuickJS departs from ECMA-262 (outside Unicode
// mode a class escape, a hyphen and the atom after it, `[\d-a]`; a backslash-k in a class
// of a pattern with named groups).

function codes(value) {
    if (typeof value !== "string") return String(value);
    var out = [];
    for (var i = 0; i < value.length; i++) {
        var c = value.charCodeAt(i);
        out.push(c >= 0x20 && c < 0x7f ? value[i] : "\\u" + c.toString(16));
    }
    return '"' + out.join("") + '"';
}

function list(array) {
    if (array === null || array === undefined) return String(array);
    var out = [];
    for (var i = 0; i < array.length; i++) out.push(codes(array[i]));
    return "[" + out.join(", ") + "]";
}

function groups(found) {
    if (found.groups === undefined) return "no groups";
    var keys = Object.keys(found.groups), out = [];
    for (var i = 0; i < keys.length; i++) out.push(keys[i] + "=" + codes(found.groups[keys[i]]));
    return "{" + out.join(", ") + "}";
}

var corpus = [
    ["a|ab", ["abc", "xab"]],
    ["(a|ab)(c|bcd)(d*)", ["abcd", "xabcde"]],
    ["(?:a*)*b", ["aaab", "aac"]],
    ["(a*)+", ["b", "aab"]],
    ["(a*?)x", ["aax", "x"]],
    ["(z)((a+)?(b+)?(c))*", ["zaacbbbcac"]],
    ["(.*?)a(?!(a+)b\\2c)\\2(.*)", ["baaabaac"]],
    ["(?=(a+))a*b\\1", ["baaabac"]],
    ["(?<=\\$)\\d+(\\.\\d*)?", ["cost $10.53 or $7"]],
    ["(?<!\\$)\\b\\d+", ["$10 and 20"]],
    ["(?<=(\\d+)(\\d+))$", ["1053"]],
    ["\\b\\w+\\b", ["one, two-three"]],
    ["^\\s*|\\s*$", ["  pad  "]],
    ["[^aeiou\\s]+", ["the quick brown"]],
    ["\\u{1F600}|\\uD83D", ["😀\uD83D!"]],
    [".", ["😀a\uDC00"]],
    ["[😀-🙏]", ["x😃y"]],
    ["\\p{Lu}+", ["abcDEFgÀĀx"]],
    ["\\P{L}", ["a1bé2"]],
    ["\\p{Script=Greek}+", ["abcαβγd"]],
    ["(?<year>\\d{4})-(?<month>\\d\\d)", ["2024-05 and 1999-12"]],
    ["(?:(?<x>a)|(?<x>b))\\k<x>", ["aa bb ab"]],
    ["(?i:a)b", ["Ab AB ab"]],
    ["(?-i:a)b", ["aB AB"]],
    ["\\w", ["ſK k"]],
    ["[\\w-]+", ["a-b_c d"]],
    ["^.$", ["\n", "a", "😀"]],
    ["^b", ["a\nb\nb"]],
    ["a$", ["a\na\r\na"]],
    ["[a-z]", ["K k K"]],
    ["\\S+", ["　x y﻿z"]],
    ["(a)|b", ["ba"]],
    ["", ["ab", "😀"]],
    ["\\B", ["ab c"]],
    ["a{2,3}?", ["aaaa"]],
    ["(?:ab){2}", ["ababab"]],
];
var flagSets = ["g", "gu", "gi", "giu", "gm", "gs", "gy", "gd"];

for (var c = 0; c < corpus.length; c++) {
    for (var f = 0; f < flagSets.length; f++) {
        var flags = flagSets[f], made;
        try {
            made = new RegExp(corpus[c][0], flags);
        } catch (e) {
            print(corpus[c][0], flags, "threw", e.constructor.name);
            continue;
        }
        for (var s = 0; s < corpus[c][1].length; s++) {
            var input = corpus[c][1][s], found, line = [], count = 0;
            made.lastIndex = 0;
            while ((found = made.exec(input)) !== null && count++ < 20) {
                line.push(found.index + ":" + list(found) + " " + groups(found) + " last " + made.lastIndex +
                    (found.indices ? " at " + found.indices[0][0] + "-" + found.indices[0][1] : ""));
                if (found[0] === "") made.lastIndex++;
            }
            print(corpus[c][0], flags, codes(input), line.join(" | "));
            print("  replace", codes(input.replace(made, "<$&|$1|$`|$'>")),
                "split", list(input.split(new RegExp(corpus[c][0], flags.replace("g", "")))),
                "match", list(input.match(made)), "search", input.search(made));
            var all = input.matchAll(made), step, items = [];
            while (!(step = all.next()).done && items.length < 20) items.push(step.value.index + codes(step.value[0]));
            print("  matchAll", items.join(" "), "test", made.test(input), made.lastIndex);
        }
    }
}

print(/a/.exec("bab").index, /(?:)/g.exec("ab").index, String(/[/]\//), String(new RegExp("\n")));
print(new RegExp("a", "dgimsuy").flags, RegExp("a", "v").unicodeSets, RegExp.escape("1+1=2?"));
var sticky = /a/y; print(sticky.test("ba"), sticky.lastIndex, (sticky.lastIndex = 1, sticky.test("ba")), sticky.lastIndex);
print("aaa".replace(/a/g, function (m, i) { return i; }), "a-b-c".split(/-/, 2), "abc".split(/(b)|x/));
