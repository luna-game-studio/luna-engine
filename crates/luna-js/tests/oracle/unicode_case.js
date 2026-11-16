// Case conversion of strings that mix scripts, combining marks and the letters with special
// casing: the full mappings to several characters (sharp s, the ligatures, the dotted
// capital I), the final sigma, which depends on the cased and case-ignorable characters
// around it, and lone surrogates, which stay. The locale forms are the same mappings
// without Intl's locales. Printed as code points, so no terminal decides what is shown.

function codes(text) {
    var out = [];
    for (var i = 0; i < text.length; i++) out.push(text.charCodeAt(i).toString(16));
    return out.join(" ");
}

var samples = [
    "Straße", "ﬃ ﬄ ﬅ ﬆ", "İstanbul", "ı I i", "ŉ ǰ ΐ ΰ և ẖ ẗ ẘ ẙ ẚ ᾀ ᾳ ῼ",
    "ΟΔΥΣΣΕΥΣ", "Σ", "AΣ", "AΣb", "AͅΣ", "A­Σ.", "AΣͅ", "AΣͅb",
    "A.Σ", "'Σ'", "𐐀𐐨", "\uD800 a \uDC00", "Ǆ ǅ ǆ ǈ ǋ ǲ",
    "ΆΈΉΊΌΎΏ άέήίόύώ", "Ꭰ Ꮿ ꭰ ꮿ", "Ⓐ ⓐ Ⅻ ⅻ", "😀 ﬀ Ǳ", "ß".repeat(3),
    "ǅǈǋǲ", "ᲀ ᲈ ᾈ ᾼ", "Ա Ֆ ա ֆ", "Ꙁ ꙁ Ꚛ ꚛ", "𐒰 𐓘", "𖹀 𖹠",
];
for (var i = 0; i < samples.length; i++) {
    var s = samples[i];
    print(codes(s.toUpperCase()), "|", codes(s.toLowerCase()), "|",
        s.toLocaleUpperCase() === s.toUpperCase(), s.toLocaleLowerCase() === s.toLowerCase());
}
