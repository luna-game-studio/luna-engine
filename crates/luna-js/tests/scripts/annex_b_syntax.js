// What Annex B adds to a script's syntax.
<!-- an HTML-like comment opens a line
print('after an opening comment');
var x = 1; <!-- and runs to the end of the line
--> a closing one at the start of a line
/* and after a comment */ --> on the same line
print('after a closing comment', x);
print(1 <!--2
);

// Legacy octal literals and escapes.
print(010 === 8, 017, 08, 09.5, 0777);
print("\101" === "A", "\0" === "\x00", "\7" === "\x07", "\08".length, "\400".length, '\101\102');

// A labelled function declaration, and one that is an if statement's clause.
outer: function labelled() { return 'labelled'; }
print(labelled());
if (true) function chosen() { return 'chosen'; } else function other() { return 'other'; }
print(chosen(), typeof other);
if (false) ; else function alternative() { return 'alternative'; }
print(alternative());
function scoped() {
    print(typeof clause);
    if (true) function clause() {}
    return typeof clause;
}
print(scoped());

// A for-in head with an initialiser in a var declaration.
var seen = [];
for (var i = 'initial' in {}) ;
print(i);
for (var k = 0 in { a: 1, b: 2 }) seen.push(k);
print(seen.join(), k);
var j = 0;
for (var j = (seen.push('run'), 5) in null) ;
print(j, seen.length);
