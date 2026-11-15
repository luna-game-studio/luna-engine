// Number.prototype.toString in a radix other than 10, where ECMA-262 leaves the digits of
// a fraction and the length of a long integer to the implementation: luna-js writes
// official QuickJS's, the fewest digits in that radix that read back as the Number, never
// with an exponent. Covered: every radix from 2 to 36, fractions, integers past 2^53,
// the largest and the smallest Numbers, subnormals, negative values, -0, NaN and the
// infinities, and Number objects.

var numbers = [
    0, -0, 1, -1, 0.5, 0.1, -0.1, 1 / 3, 2 / 3, 123.456, -123.456, 1e-7, 1.5e-10, 0.000001,
    255, 4294967295, 4294967296.5, 9007199254740991, 9007199254740993, 2 ** 64, 1e21, 1e100,
    -1e308, 1.7976931348623157e308, 5e-324, 2.2250738585072014e-308, 2.225073858507201e-308,
    Math.PI, Math.E, 2 ** -24, 3 * 2 ** -30, 0.30000000000000004, 1 - 2 ** -53, NaN, 1 / 0,
    -1 / 0,
];
for (var radix = 2; radix <= 36; radix++) {
    var line = [];
    for (var i = 0; i < numbers.length; i++) line.push(numbers[i].toString(radix));
    print(radix, line.join(" "));
}
print(new Number(0.75).toString(2), Number.prototype.toString.call(-10.25, 16));
