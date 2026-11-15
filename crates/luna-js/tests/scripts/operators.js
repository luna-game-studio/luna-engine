// Arithmetic: int32 results that overflow become doubles.
print(1 + 2, 7 - 10, 6 * 7, 7 / 2, 2147483647 + 1, -2147483648 - 1, 65536 * 65536);
print(2147483647 * 2, 46341 * 46341, -2147483648 * -1, 1 / 3, 0.1 + 0.2, 1e21, 1e-7, 123456789012345680000);
print(5 % 3, -5 % 3, 5 % -3, 5.5 % 2, 1 / (-5 % 5), 1 / (0 * -1), 1 / (-0 + 0), 7 % 0);
print(2 ** 10, 2 ** -1, 2 ** 0.5, (-8) ** (1 / 3), 2 ** 3 ** 2, 0 ** 0, NaN ** 0, 1 ** Infinity);
print(-(0), 1 / -(0), -(-2147483648), +"12", +"", +" 0x1F ", +"1e3", +"abc", +true, +null, +undefined);
var n = 2147483647;
n++;
print(n, n | 0, ++n, n--, n);
var m = -2147483648;
m--;
print(m, typeof m);

// Bitwise and shift operators work on 32 bits.
print(5 & 3, 5 | 3, 5 ^ 3, ~5, ~~3.7, 1 << 31, 1 << 32, 1 << 33, -1 >> 28, -1 >>> 28, -1 >>> 0);
print(4294967296 | 0, 4294967297 | 0, 2147483648 | 0, -2147483649 | 0, 1.9 | 0, -1.9 | 0, NaN | 0, Infinity | 0);
print("8" >> 1, "abc" & 1, null | 5, 256 >> 33, 3 << -1, 1e10 >>> 3, -5 >>> 1);

// Strings and + between types.
print("a" + "b", "a" + 1, 1 + "a", 1 + 2 + "a", "a" + 1 + 2, "5" * "4", "5" - 2, "5" + 2, 1 + null, 1 + undefined);
print("" + true + null + undefined + 1.5 + -0, "ab"[1], "ab".length, "ab"[5]);

// == across types.
print(1 == 1, 1 == "1", 0 == "", 0 == "0", "" == "0", null == undefined, null == 0, undefined == 0, NaN == NaN);
print(true == 1, true == "1", false == "", true == 2, null == false, undefined == false, "1" == 1.0, "a" == "A");
var o = {};
print(o == o, o == {}, o != {}, 1 != "1", 1 !== "1", 1 === 1.0, "a" === "a", NaN !== NaN, 0 === -0, null === null);

// Relational on numbers and strings.
print(1 < 2, 2 < 1, 1 <= 1, "a" < "b", "a" < "B", "10" < "9", 10 < "9", "10" < 9, "a" < 1, 1 < "a");
print(NaN < 1, NaN >= 1, undefined < 1, null < 1, null >= 0, "ab" < "abc", "abc" <= "ab", true > false, 2 >= "2");

// typeof, void, delete, in, instanceof.
var obj = {a: 1, b: 2};
print(typeof 1, typeof "", typeof true, typeof undefined, typeof null, typeof {}, typeof [], typeof nothing, typeof print);
print(void 0, void "x", delete obj.a, obj.a, "a" in obj, "b" in obj, delete obj["b"], "b" in obj, delete obj.missing);
print("length" in [], 0 in [5], 1 in [5], "missing" in {}, delete 1, typeof typeof 1);
var proto = {};
print.prototype = proto;
print({} instanceof print, proto instanceof print, 1 instanceof print);

// Operands are evaluated left to right, and an assignment sees the old left operand.
var x = 1;
print(x + (x = 5), x, x * (x = 2) + x, (x = 3) + x);
var s = "";
s += 1;
s += 2;
s = s + s;
print(s, s.length);
var k = 10;
k -= 3; k *= 2; k /= 7; k %= 5; k **= 3; k <<= 2; k >>= 1; k >>>= 1; k |= 9; k &= 12; k ^= 5;
print(k, x++ + ++x, x, x-- - --x, x);
var arr = [1, 2];
arr[0] += 10;
arr[arr.length] = 3;
obj.count = 1;
obj.count++;
++obj["count"];
print(arr.length, arr[2], obj.count, arr[0]++, arr[0], --arr[1]);
