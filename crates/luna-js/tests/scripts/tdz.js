// A let read before its declaration runs throws a ReferenceError, and typeof does too.
{
  print(typeof neverDeclared);
  let quiet = 1;
  print(quiet);
}
let ok = 1;
{
  print(ok);
  if (ok) {
    print(typeof early);
    let early = 2;
  }
}
print("not reached");
