// A Number as a string in radix 10, where ECMA-262 lets an implementation choose among
// the digit strings that are as close: luna-js writes the shortest digits that read back
// as the same Number, as official QuickJS's dtoa does. Covered: integers up to and past
// 2^53, the switch to an exponent at 1e21 and below 1e-6, the largest and smallest
// Numbers, subnormals, values whose shortest digits are 17 long, values halfway between
// two strings of that length (the one that ends even is written), -0, NaN and the
// infinities; as `"" + n`, as String(n) and as the property key a Number becomes.
//
// A departure, never compared: a power of two such as 2 ** -24, where the Number below is
// half as far as the one above and fewer digits read back than official QuickJS writes.
// luna-js writes the fewest (5.960464477539063e-8), as ECMA-262's Number::toString asks
// and V8 does; official QuickJS writes 17 (5.9604644775390625e-8).

var numbers = [
    0, -0, 1, -1, 10, 100, 123456789, 2147483647, 2147483648, -2147483648, 4294967295,
    4294967296, 9007199254740991, 9007199254740992, 9007199254740993, -9007199254740991,
    1e20, 123456789012345680000, 999999999999999900000, 1e21, 1.5e21, -1e21, 1e22, 1e100,
    1.7976931348623157e308, 1.7976931348623157e309, 0.5, 0.1, 0.2, 0.1 + 0.2, 1 / 3, 2 / 3,
    0.000001, 0.0000001, 1.5e-7, 0.00000123, 123.456, 1.0000000000000002, 0.30000000000000004,
    2097152 + 1 / 2048, 2097152 + 3 / 2048, -9007199254740992 / 4294967295,
    5e-324, 2.2250738585072014e-308, 2.225073858507201e-308, 4.35, 0.000001234, 1e-7, 1.1e-7,
    1e300 * 10, 123e-20, 4.9406564584124654e-324, 9.5e-7, 1.2345678901234567e+29,
    72057594037927940, 8.41e21, 5e-7, 25, 1e23, 9.999999999999999e22, NaN, 1 / 0, -1 / 0,
];
for (var i = 0; i < numbers.length; i++) {
    var n = numbers[i], keyed = {};
    keyed[n] = 1;
    print("" + n, String(n), Object.keys(keyed)[0]);
}
