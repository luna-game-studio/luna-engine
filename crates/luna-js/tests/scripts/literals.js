// Object literals: identifier, string and number keys, and computed ones.
var key = "computed";
var o = {a: 1, "b c": 2, 3: "three", 0.5: "half", [key + 1]: 4, nested: {deep: [1, {x: 2}]}};
print(o.a, o["b c"], o[3], o["3"], o[0.5], o.computed1, o.nested.deep[1].x, o.missing);
var dup = {a: 1, a: 2, 1e3: "k"};
print(dup.a, dup[1000], dup["1000"]);

// Array literals: holes count for the length and read as undefined.
var arr = [1, , 3, , ];
print(arr.length, arr[0], arr[1], 1 in arr, 2 in arr, arr[2]);
var empty = [];
var nested = [[1, 2], [3, [4, 5]], []];
print(empty.length, nested.length, nested[1][1][0], nested[2].length, [,].length, [1, 2, 3].length);
arr.length = 1;
print(arr[0], arr[2], arr.length);

// Templates.
var n = 7;
print(`plain`, `n is ${n}`, `${n}${n + 1}`, `a${1}b${"two"}c${null}d${undefined}e`, `line
break`, `A\x42\n`.length, `${true}|${1.5}`);
print("esc\t\"q\" 'x' \\ é \u{1F600}".length, 'single "d"', "\0".length, "a\
b");
print(0x10, 0o17, 0b101, 1_000, .5, 5., 1e3, 0.1e-2, 017, 08);

// Optional chaining stops at null and undefined.
var maybe = null;
var there = {inner: {value: 1, list: [10]}, zero: 0};
print(maybe?.x, maybe?.x.y.z, maybe?.[0], there?.inner.value, there.inner?.list[0], there.none?.value, there.zero?.x);
print(there?.["inner"]["value"], there.inner.missing?.[0].deeper, (maybe?.x) === undefined);

// ?? and the logical assignments evaluate their right side only when needed.
var hits = 0;
var a = null, b = 0, c = "set", d;
a ??= (hits++, "filled");
b ??= (hits++, "filled");
b ||= (hits++, "or");
c ||= (hits++, "or");
c &&= (hits++, "and");
d &&= (hits++, "and");
print(a, b, c, d, hits);
there.inner.value ??= 5;
there.inner.absent ??= 6;
there.zero ||= 7;
there["zero"] &&= 8;
print(there.inner.value, there.inner.absent, there.zero, null ?? undefined ?? 0 ?? 1, (0 || null) ?? "last");

// A string key keeps a surrogate that has no other half, as a key and as a function's name.
var lone = { "\uD83D": 1, "\uDE00x": 2, "�": 3, get "\uDBFF"() { return 4; }, "\uD800": function () {} };
print(lone["\uD83D"], lone["\uDE00" + "x"], lone["�"], lone["\uDBFF"], lone["\uD800"].name === "\uD800");
print("\uD83D" in lone, "😀" in lone, lone["\uD800"].name.length);
print("\uD83D".length, "\uD83D" + "\uDE00" === "😀", `\uD83D${1}\uDE00`.length, "\uD83D" === "�");
