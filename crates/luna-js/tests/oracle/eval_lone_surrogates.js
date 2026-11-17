// Text given to eval and to the constructors of functions that holds a surrogate without
// its other half: string literals, template literals (cooked and raw) and regular
// expression bodies keep it as the code unit it is, after a backslash too; a function's
// source text keeps it; elsewhere it is a SyntaxError. Escapes the text spells stay as
// they are. Nothing here is implementation-defined; official QuickJS and luna-js both
// follow ECMA-262.
function units(s) {
  var r = [];
  for (var i = 0; i < s.length; i++) r.push(s.charCodeAt(i).toString(16));
  return r.join(' ');
}
for (var c of ['\uD800', '\uDBFF', '\uDC00', '\uDFFF']) {
  out(units(eval('"' + c + '"')), units(eval("'\\" + c + "'")), units(eval('"' + c + '0123"')));
  out(units(eval('`' + c + '`')), units(eval('String.raw`' + c + '`')), units(eval('String.raw`\\' + c + '${1}' + c + '`')));
  out(units(eval('/' + c + '/').source), units(eval('/\\' + c + '/').source), units(eval('/[\\\\' + c + ']/g').source));
  out(eval('/' + c + '/').test(c), eval('/' + c + '/u').test(c), eval('/[' + c + ']/').test(c), eval('/^.$/u').test(c));
  var text = 'function () { return "' + c + '"; }';
  out(eval('(' + text + ')').toString() === text, units(eval('(' + text + ')')()));
  out(units(Function('return "' + c + '"')()), Function('a = "' + c + '"', '').toString() === 'function anonymous(a = "' + c + '"\n) {\n\n}');
  out(units(eval('// ' + c + '\n"after a comment"')), units(eval('/* ' + c + ' */ 1').toString()));
  try { eval('var a' + c); out('declared'); } catch (e) { out(e.constructor.name); }
  try { eval(c); out('ran'); } catch (e) { out(e.constructor.name); }
  try { eval('\\' + c); out('ran'); } catch (e) { out(e.constructor.name); }
}
out(units(eval('String.raw`\\uD800`')), units(eval('"\\uD800' + '\uDC00' + '"')), units(eval('"\uD800" + "\uDC00"')));
out(units(eval('"\\\\' + '\uD800' + '"')), units(eval('/\\\\' + '\uDC00' + '/').source));
out(units(eval('"' + '\uDC00\uD800' + '"')), units(eval('`${"' + '\uD800' + '"}`')));
