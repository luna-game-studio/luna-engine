// Nested object and array patterns.
var { a, b: { c, d: [e, f] } } = { a: 1, b: { c: 2, d: [3, 4] } };
print(a, c, e, f);
let [[g, h], { i }] = [[5, 6], { i: 7 }];
print(g, h, i);

// A default is evaluated only when the value is undefined.
var evaluated = [];
function mark(name, value) { evaluated.push(name); return value; }
var { p = mark("p", 1), q = mark("q", 2), r = mark("r", 3) } = { p: null, q: undefined };
print(p, q, r, evaluated.join());
var [s = mark("s", 4), t = mark("t", 5)] = [0];
print(s, t, evaluated.join());

// Holes skip a value; a pattern longer than the array gets undefined.
var [, second, , fourth, fifth] = [1, 2, 3, 4];
print(second, fourth, fifth);

// Rest elements take what is left, also nothing.
var [head, ...tail] = [1, 2, 3];
var [only, ...none] = [1];
print(head, tail.length, tail[0], tail[1], none.length);

// Rest properties copy the own enumerable keys in order and leave out the named ones.
var source = { z: 1, y: 2, 1: "one", x: 3 };
Object.defineProperty(source, "hidden", { value: 4, enumerable: false });
var symbol = Symbol("s");
source[symbol] = 5;
var { y, ...others } = source;
print(y, Object.keys(others).join(), others[symbol], "hidden" in others);
var key = "x";
var { [key]: picked, ...rest } = { x: 1, w: 2 };
print(picked, Object.keys(rest).join());

// Destructuring parameters, with their defaults.
function point({ x = 0, y = 0 } = {}, [z = 0] = []) { return x + "," + y + "," + z; }
print(point(), point({ x: 1 }), point({ y: 2 }, [3]));
var arrow = ({ length }, ...[first, last]) => length + first + last;
print(arrow("abc", 10, 20));

// Assignment patterns: names, members and nested patterns.
var target = {}, list = [];
({ a: target.a, b: list[0], c: [target.c] } = { a: 1, b: 2, c: [3] });
print(target.a, list[0], target.c);
var m, n;
[m, n] = [n, m] = [1, 2];
print(m, n);
var result = ({ m, n } = { m: 8, n: 9 });
print(m, n, result.m);

// What cannot be destructured throws a TypeError.
try { var { u } = null; } catch (error) { print(error.constructor.name); }
try { var [v] = {}; } catch (error) { print(error.constructor.name); }
try { ({} = undefined); } catch (error) { print(error.constructor.name); }

// A string is destructured as code points, and as an object of its indices.
var [c1, c2] = "😀z";
var { 0: first, length: size } = "abc";
print(c1.length, c2, first, size);

// A function default takes the name of its binding.
var { named = function () {}, arrowed = () => {} } = {};
print(named.name, arrowed.name);

// catch parameters destructure.
try { throw { code: 1, detail: [2, 3] }; } catch ({ code, detail: [, last] }) { print(code, last); }
