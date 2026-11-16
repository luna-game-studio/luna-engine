// BigInt.prototype.toString in every radix from 2 to 36, which ECMA-262 defines exactly
// but whose digits an engine computes by its own division: luna-js gives official
// QuickJS's. Covered: 0, the edges of a word and of the limbs of both signs, long values
// of thousands of digits, and BigInt objects.

var values = [0n, 1n, -1n, 35n, -36n, 2n ** 63n - 1n, -(2n ** 63n), 2n ** 64n, -(2n ** 64n) + 1n,
    2n ** 128n + 1n, -(3n ** 200n), 10n ** 300n - 1n, 2n ** 3000n + 7n];
for (var radix = 2; radix <= 36; radix++) {
    var line = [];
    for (var i = 0; i < values.length; i++) line.push(values[i].toString(radix));
    print(radix, line.join(" "));
}
print(Object(-255n).toString(16), BigInt.prototype.toString.call(Object(2n ** 70n), 36), String(-(10n ** 30n)));
