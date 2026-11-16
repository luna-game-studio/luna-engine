// The four normalization forms of strings that mix scripts, combining marks out of order,
// compatibility characters, Hangul syllables and their jamo, the exclusions from
// composition, and lone surrogates, which stay. Printed as code units.

function codes(text) {
    var out = [];
    for (var i = 0; i < text.length; i++) out.push(text.charCodeAt(i).toString(16));
    return out.join(" ");
}

var samples = [
    "ẛ̣", "Å", "Å", "Å", "q̣̇",
    "ḍ̇", "ḍ̇", "Ḍ̇", "ﬁ", "⁵", "ẛ",
    "가각각", "가", "흟", "퓛",
    "क़", "⫝̸", "ཱི", "ﷺ", "㌀", "½", "̀́̂",
    "ệ́", "\uD800́", "a\uDC00́", "𝅗𝅥𝅥",
    "丽", "café", "ÅΩ", "ᾀͅ", "Ǆ", "ೋ",
];
var forms = ["NFC", "NFD", "NFKC", "NFKD"];
for (var i = 0; i < samples.length; i++) {
    var line = [];
    for (var f = 0; f < forms.length; f++) line.push(codes(samples[i].normalize(forms[f])));
    print(line.join(" | "), samples[i].normalize() === samples[i].normalize("NFC"));
}
