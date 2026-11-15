// var is hoisted to the top of the script, undefined until its assignment runs.
print(early, typeof early, typeof later);
var early = 1;
{
  var later = 2;
}
print(early, later, this.early, this.later, delete early, delete this.later);
var early;
print(early);
implicit = 5;
print(implicit, delete implicit, typeof implicit);

// let and const are block scoped.
let top = "top";
const fixed = "fixed";
{
  let top = "inner";
  const fixed = 2;
  print(top, fixed);
  {
    let top;
    print(top);
    top = fixed + 1;
    print(top);
  }
  print(top);
}
print(top, fixed, this.top, typeof this.fixed);
let again = 1, more = again + 1;
again += more;
print(again, more);
if (true) { let scoped = 1; var leaked = scoped + 1; }
print(typeof scoped, leaked);
for (let i = 0; i < 2; i++) { const twice = i * 2; print(twice); }

// An assignment to a const throws a TypeError, after its right side has run.
var ran = 0;
const c = 1;
print(c);
c = (ran = 1, 2);
print("not reached");
