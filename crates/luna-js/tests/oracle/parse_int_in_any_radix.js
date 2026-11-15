// parseInt of digits in a radix that is not 2, 4, 8, 10, 16 or 32, where ECMA-262 lets an
// implementation approximate the integer: luna-js gives the double nearest the exact
// integer, half way to the even one, as official QuickJS does. Covered: integers past
// 2^53 in radix 3, 5, 7, 9, 12 and 36, two of them half way between two doubles, and
// digits past the largest double.

var cases = [
    ["9007199254740992", 12],
    ["zzzzzzzzzzzzzzzzzzzzzz", 36],
    ["88888888888888888888888888888888", 9],
    ["1121202011211211122211100012101120", 3],
    ["1121202011211211122211100012101122", 3],
    ["5350140446150306060", 7],
    ["34132411211412413323101404", 5],
    ["34132411211412413323101410", 5],
    ["-000zz", 36],
];
for (var i = 0; i < cases.length; i++) print(cases[i][0], cases[i][1], parseInt(cases[i][0], cases[i][1]));
var long = "z";
for (var i = 0; i < 10; i++) long = long + long;
print(parseInt(long, 36), parseInt("-" + long, 35), parseInt(long, 3));
