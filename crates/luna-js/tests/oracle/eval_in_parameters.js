// The variables a direct eval declares in a function's parameters: in a scope of the
// parameters, apart from the body's variables of the same name, in arrow functions and
// others, and `arguments` declared that way in an arrow. Nothing here is
// implementation-defined; official QuickJS and luna-js both follow ECMA-262.
var x = 'outside', probe;
var arrow = (a = eval('var x = "param"'), read = () => x) => {
  var x = 'body';
  probe = () => x;
  return read();
};
out(arrow(), probe(), x);
function plain(a = eval('var x = "param"'), read = () => x) {
  var x = 'body';
  probe = () => x;
  return read();
}
out(plain(), probe(), x);
var unshadowed = (a = eval('var y = "param"'), read = () => y) => {
  probe = () => y;
  return read();
};
out(unshadowed(), probe(), typeof y);
var later = (a = () => z, b = eval('var z = "param"')) => {
  var z = 'body';
  return [a(), z];
};
out(later());
var args = (a = eval('var arguments = "param"'), read = () => arguments) => {
  var arguments = 'body';
  return [arguments, read()];
};
out(args());
function named(a = eval('var named = 1'), read = () => named) {
  return read();
}
out(named(), typeof named);
