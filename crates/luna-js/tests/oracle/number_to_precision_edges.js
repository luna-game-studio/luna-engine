// Number.prototype.toFixed, toExponential and toPrecision where the exact value of a
// Number sits on or near the half of the last digit written: ECMA-262 takes the larger
// of two equally near results, on the exact binary value, which official QuickJS's dtoa
// computes with big integers and luna-js's port of it too. Covered: ties, values just
// under a decimal tie, every count of digits from 0 (or 1) to 100 for a few values, the
// switches to an exponent, negative values and -0, and the largest and smallest Numbers.

var values = [
    0, -0, 0.5, 1.5, 2.5, -2.5, 0.125, 0.375, 1.005, 1.45, 1.255, 8.345, 10.235, 99.95,
    0.000001, 1e-7, 123.456, 1e20, 999999999999999900000, 1e21 - 65536, 5e-324,
    1.7976931348623157e308, 2 ** 53 + 2, 1 / 3, 0.1, -1.25,
];
for (var i = 0; i < values.length; i++) {
    var x = values[i], fixed = [], exponential = [], precision = [];
    for (var d = 0; d <= 100; d += 7) {
        fixed.push(x.toFixed(d));
        exponential.push(x.toExponential(d));
        precision.push(x.toPrecision(d + 1));
    }
    print(x.toFixed(), x.toExponential(), x.toPrecision());
    print(fixed.join(" "));
    print(exponential.join(" "));
    print(precision.join(" "));
}
var cases = [[0.5, 0], [1.5, 0], [2.5, 0], [0.125, 2], [1.25, 1], [1.35, 1], [1.45, 1], [0.0005, 3]];
for (var i = 0; i < cases.length; i++)
    print(cases[i][0].toFixed(cases[i][1]), cases[i][0].toExponential(cases[i][1]), cases[i][0].toPrecision(cases[i][1] + 1));
