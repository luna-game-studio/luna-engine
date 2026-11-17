//! A generator of programs from a seed, for comparing `luna-js` with an oracle: every
//! operator over the edge values of [`EDGES`], and statements over what the engine has:
//! expressions and their coercions, objects and arrays whose shapes change, closures,
//! exceptions and control flow. A program prints what it computes through the printer of
//! [`crate::testing::oracle`], and [`check`] runs it on both engines and reduces a
//! difference to the statements that keep it.
//!
//! A generated program stays inside what the two engines are compared on. It never reads
//! a message or `stack`, never recurses or grows a value without bound, never lists the
//! keys of an intrinsic or of the global object, and uses `**` only where ECMA-262 gives
//! the result exactly: the other powers are the math library's, as are `Math`'s
//! transcendental functions, which it never calls. An HTML method of `String.prototype`
//! is given a string: official QuickJS throws for `null` and `undefined`, where ECMA-262
//! writes them. A `Date` is made from a value, never from the clock, which the generated
//! program's host does not have. A count `repeat` and a length `padStart` take is kept
//! small, so that no string made is long: making one costs luna-js fuel per byte. The String
//! wrapper whose keys are listed is made of what `flat` gives, so that the list of its keys
//! never comes back as a longer string, round after round.
//!
//! It also uses `Array`'s methods, `Map`, `Set`, `WeakMap` and `groupBy`, iterator helpers
//! over a generator, proxies that log their traps or break an invariant, and weak
//! references and finalization registries. A proxy is never given to `toSorted`,
//! `toReversed`, `toSpliced` or `with`, where official QuickJS asks `has` before each
//! `get`. A weak reference's target and a registered target die only in a cycle, made in a
//! function that returned, and `gc()` runs before anything tells whether they did: official
//! QuickJS frees a target whose count reaches zero at once, where luna-js keeps a
//! dereferenced one to the end of the job, and queues a callback for each cell where
//! luna-js queues one cleanup for its registry.
//!
//! It also uses `ArrayBuffer`, `SharedArrayBuffer`, `DataView`, typed arrays and `Atomics`
//! on one thread, where it stores no NaN (the bits of a stored NaN are the engine's), never
//! grows a shared buffer (official QuickJS, run without a host's allocator for shared
//! buffers, allocates only their first length and reads past it once they grow), never
//! resizes a buffer that is not resizable or transfers one past its maximum, and starts a
//! view that tracks a resizable buffer at 0: in each of these official QuickJS throws
//! another error than ECMA-262's. Nor does it ask an `Int8Array` for `lastIndexOf`, where
//! official QuickJS compares a negative value with the element's unsigned byte and never
//! finds it.

use std::collections::BTreeSet;
use std::fmt;

use crate::regexp::{Budget, Flags, Program};
use crate::testing::oracle::{Ended, MODULE_MARK, Outcome, difference, program, run};

/// The edge values operands take, as JavaScript writes them.
pub const EDGES: &[&str] = &[
    "NaN",
    "0",
    "-0",
    "Infinity",
    "-Infinity",
    "1",
    "-1",
    "0.5",
    "-1.5",
    "2147483647",
    "2147483648",
    "2147483649",
    "-2147483648",
    "-2147483649",
    "4294967295",
    "4294967296",
    "4294967297",
    "9007199254740991",
    "9007199254740992",
    "9007199254740993",
    "-9007199254740992",
    "-9007199254740993",
    "1e21",
    "1e-7",
    "5e-324",
    "1.7976931348623157e308",
    "\"\"",
    "\"\\uD800\"",
    "\"a\\uDC00\"",
    "\"1\"",
    "\" 12 \"",
    "\"0x1f\"",
    "\"abc\"",
    "\"1e3\"",
    "\"-0\"",
    "null",
    "undefined",
    "true",
    "false",
    "({})",
    "[]",
    "[7]",
    "[1, 2]",
    "({ valueOf: function () { return 42; } })",
    "({ toString: function () { return \"7\"; } })",
    "({ valueOf: function () { return \"v\"; }, toString: function () { return \"s\"; } })",
    "({ valueOf: function () { return {}; }, toString: function () { return {}; } })",
    "({ [Symbol.toPrimitive]: function (hint) { return hint; } })",
    "Symbol.for(\"s\")",
    "(function f(a) { return a; })",
    "0n",
    "1n",
    "-1n",
    "(2n ** 64n)",
    "(-(2n ** 63n) - 1n)",
    "\"\\u00e9a\\u00ff\"",
    "\"\\u20ac\\uD83D\\uDE00b\"",
    "\"\\t a%41\\u3000\"",
    "\"A\\u03a3\\u0345 stra\\u00dfe\\ufb03 \\u0130\\u1e9b\\u0323\\uac01\\u1100\\u1161\"",
];

/// How an operator is written around its operands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Between two operands.
    Binary,
    /// Before one operand.
    Prefix,
    /// An assignment to a variable that holds the left operand.
    Assign,
    /// `++` or `--` before or after a variable that holds the operand.
    Update,
    /// `?:`, whose test is the left operand.
    Conditional,
}

/// Every operator, by the name the generator records it under.
pub const OPERATORS: &[&str] = &[
    "+",
    "-",
    "*",
    "/",
    "%",
    "**",
    "|",
    "&",
    "^",
    "<<",
    ">>",
    ">>>",
    "<",
    "<=",
    ">",
    ">=",
    "==",
    "!=",
    "===",
    "!==",
    "&&",
    "||",
    "??",
    "in",
    "instanceof",
    ",",
    "unary -",
    "unary +",
    "!",
    "~",
    "typeof",
    "void",
    "=",
    "+=",
    "-=",
    "*=",
    "/=",
    "%=",
    "**=",
    "|=",
    "&=",
    "^=",
    "<<=",
    ">>=",
    ">>>=",
    "&&=",
    "||=",
    "??=",
    "prefix ++",
    "prefix --",
    "postfix ++",
    "postfix --",
    "?:",
];

/// The operands a power takes opposite an edge value: with one of these as base or as
/// exponent ECMA-262 gives the result exactly.
const POWERS: &[&str] = &["NaN", "0", "-0", "Infinity", "-Infinity", "1"];

/// The operators statements outside the table of edge values draw from.
const BINARY: &[&str] = &[
    "+",
    "-",
    "*",
    "/",
    "%",
    "|",
    "&",
    "^",
    "<<",
    ">>",
    ">>>",
    "<",
    "<=",
    ">",
    ">=",
    "==",
    "!=",
    "===",
    "!==",
    "&&",
    "||",
    "??",
    "in",
    "instanceof",
    ",",
];
const PREFIX: &[&str] = &["-", "+", "!", "~", "typeof", "void"];
const ASSIGN: &[&str] = &[
    "+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>=", ">>>=", "&&=", "||=", "??=",
];
/// Calls of built-in functions an expression makes: each `@` is an argument.
const CALLS: &[&str] = &[
    "String(@)",
    "Boolean(@)",
    "parseInt(@, @)",
    "parseFloat(@)",
    "isNaN(@)",
    "isFinite(@)",
    "Object.is(@, @)",
    "Array.isArray(@)",
    "Object.keys(@)",
    "Object.values(@)",
    "Object.entries(@)",
    "Object.getOwnPropertyNames(@)",
    "Object.assign({}, @, @)",
    "Object.isFrozen(@)",
    "Object.isExtensible(@)",
    "Number(@)",
    "new Number(@)",
    "Number.isInteger(@)",
    "Number.isSafeInteger(@)",
    "Number.isNaN(@)",
    "Number.isFinite(@)",
    "Number(@).toString(@)",
    "Number(@).toString(7)",
    "Number(@).toString(16)",
    "Number(@).toString(36)",
    "Number(@).toFixed(@)",
    "Number(@).toFixed(3)",
    "Number(@).toExponential(@)",
    "Number(@).toExponential(4)",
    "Number(@).toPrecision(@)",
    "Number(@).toPrecision(5)",
    "Number.prototype.valueOf.call(@)",
    "Math.max(@, @)",
    "Math.min(@, @, @)",
    "Math.abs(@)",
    "Math.floor(@)",
    "Math.ceil(@)",
    "Math.round(@)",
    "Math.trunc(@)",
    "Math.sign(@)",
    "Math.sqrt(@)",
    "Math.fround(@)",
    "Math.f16round(@)",
    "Math.clz32(@)",
    "Math.imul(@, @)",
    "BigInt(@)",
    "BigInt.asIntN(64, @)",
    "BigInt.asUintN(@, @)",
    "BigInt(@).toString(@)",
    "BigInt(@).toString(36)",
    "(Object(@) + 1n)",
    "(-(@) * (@ - 3n))",
    "((@) ** 3n)",
    "String(@).at(@)",
    "String(@).charAt(@)",
    "String(@).charCodeAt(@)",
    "String(@).codePointAt(@)",
    "String(@).concat(@, @)",
    "String(@).indexOf(@, @)",
    "String(@).lastIndexOf(@, @)",
    "String(@).includes(@, @)",
    "String(@).startsWith(@, @)",
    "String(@).endsWith(@, @)",
    "String(@).slice(@, @)",
    "String(@).substring(@, @)",
    "String(@).substr(@, @)",
    "String(@).repeat((@) % 8)",
    "String(@).repeat(3)",
    "String(@).padStart((@) % 64, @)",
    "String(@).padEnd(9, @)",
    "String(@).trim()",
    "String(@).trimStart()",
    "String(@).trimEnd()",
    "String(@).isWellFormed()",
    "String(@).toWellFormed()",
    "String(@).toUpperCase()",
    "String(@).toLowerCase()",
    "String(@).toLocaleUpperCase()",
    "String(@).normalize()",
    "String(@).normalize(@)",
    "String(@).normalize(\"NFD\")",
    "String(@).normalize(\"NFKC\")",
    "String(@).normalize(\"NFKD\")",
    "String(@).anchor(String(@))",
    "String.prototype.at.call(@, @)",
    "String.prototype.concat.call(@, @)",
    "String.fromCharCode(@, @)",
    "String.fromCodePoint(@)",
    "String.raw({ raw: [@, @] }, @)",
    "new String(@).length",
    "Object.getOwnPropertyNames(new String(flat(@)))",
    "encodeURIComponent(@)",
    "encodeURI(@)",
    "decodeURIComponent(@)",
    "decodeURI(@)",
    "escape(@)",
    "unescape(@)",
    "JSON.stringify(@)",
    "JSON.stringify([@, @], null, @)",
    "JSON.stringify({ a: @, b: [@, { c: @ }] }, null, \"\\t\")",
    "JSON.stringify({ a: @, b: @, c: @ }, [\"c\", \"a\"])",
    "JSON.stringify([@, @], function (k, v) { return typeof v === \"number\" ? v + 1 : v; })",
    "JSON.parse(String(@))",
    "JSON.parse(JSON.stringify([flat(@), { k: flat(@) }]))",
    "JSON.parse(JSON.stringify({ a: flat(@), b: [flat(@)] }), function (k, v) { return typeof v === \"string\" ? k + v : v; })",
    "new Date(@).getTime()",
    "new Date(@, @).toISOString()",
    "new Date(@, @, @, @).toString()",
    "new Date(@).toUTCString()",
    "new Date(String(@)).valueOf()",
    "Date.UTC(@, @, @)",
    "Date.parse(String(@))",
    "Date.parse(new Date(@, 5).toString())",
    "new Date(@).setMonth(@, @)",
    "new Date(2020, 0, 31).setHours(@, @)",
    "new Date(@).setUTCFullYear(@)",
    "new Date(@).getDay()",
    "new Date(@).getYear()",
    "new Date(1e12).setYear(@)",
    "JSON.stringify([new Date(@)])",
    "new Date(@) + 1",
];
/// What patterns are made of, as a literal writes them: atoms, groups, classes,
/// assertions, quantifiers, and pieces that are wrong alone, so that some patterns are not
/// patterns under some flags. A class is a piece of its own and holds no class escape before
/// a hyphen or `\\k`, and a pattern has at most one group of each name: official QuickJS
/// departs from ECMA-262 in all three, taking a name again whenever any `|` came between.
const PATTERN_PIECES: &[&str] = &[
    "a",
    "b",
    "A",
    ".",
    "\\d",
    "\\w",
    "\\W",
    "\\s",
    "\\b",
    "\\B",
    "^",
    "$",
    "[a-c]",
    "[^b]",
    "[\\d_]",
    "(a)",
    "(?:ab)",
    "(?<n>a)",
    "(?<m>b)",
    "\\1",
    "\\2",
    "\\k<n>",
    "(?=a)",
    "(?!b)",
    "(?<=a)",
    "(?<!b)",
    "\\u{1F600}",
    "\\uD83D",
    "\\uDE00",
    "\\uD83D\\uDE00",
    "\\p{L}",
    "\\P{Lu}",
    "\\p{Script=Greek}",
    "\\u017F",
    "\\x41",
    "\\cJ",
    "\\0",
    "\\n",
    "(",
    ")",
    "*",
    "+",
    "?",
    "*?",
    "{2}",
    "{1,3}",
    "|",
    "(?i:a)",
    "(?-i:A)",
    "(?s:.)",
    "[\\q{ab|c}]",
    "[\\w--b]",
    "[a-z&&\\p{L}]",
    "\\p{RGI_Emoji}",
    "[\\p{Emoji_Keycap_Sequence}\\p{RGI_Emoji_Flag_Sequence}--\\q{#\\uFE0F\\u20E3}]",
    "\\",
    "\\-",
    "\\a",
];
/// The flags of generated regular expressions.
const PATTERN_FLAGS: &[&str] = &[
    "", "g", "gi", "gu", "gy", "gm", "gs", "gv", "gd", "giu", "giv", "y",
];
/// The strings generated regular expressions are matched against.
const PATTERN_INPUTS: &[&str] = &[
    "\"aab\"",
    "\"AbC aB\"",
    "\"a\\nb\\rc\"",
    "\"\\uD83D\\uDE00a\\uD83D\"",
    "\"123 abc_9\"",
    "\"\"",
    "\"x\\u03b1\\u017F\\u212A\"",
    "\"ab\\u2028c\"",
    // A family of three, a keycap and a flag.
    "\"\\uD83D\\uDC68\\u200D\\uD83D\\uDC69\\u200D\\uD83D\\uDC67#\\uFE0F\\u20E3\\uD83C\\uDDEF\\uD83C\\uDDF5\"",
];
/// What generated replacements substitute.
const REPLACEMENTS: &[&str] = &[
    "\"$&\"",
    "\"[$1|$2]\"",
    "\"<$<n>>\"",
    "\"$$\"",
    "\"$`|$'\"",
    "\"$0$10$01\"",
    "function (m, a) { return \"<\" + m + \"|\" + a + \">\"; }",
];

/// The property names objects are given.
const PROPERTIES: &[&str] = &["a", "b", "c", "d", "e"];

/// What every program starts with: `t`, the variable assignments of the table of edge
/// values go through, and what keeps a program inside what is compared. `cap` keeps a
/// stored string short. `flat` keeps an array out of an array, so that no array holds
/// itself, and a long string out too, so that no array's text doubles with each element
/// made from it; `near` keeps a key of an array a small index or no index, so that no array
/// is long: converting an array to a string visits every index below its length, and
/// itself again when it holds itself.
const START: &[&str] = &[
    "var t;",
    "function cap(x) { return typeof x === \"string\" && x.length > 40 ? \"long\" + x.length : x; }",
    "function flat(x) { return Array.isArray(x) ? x.length : cap(x); }",
    "function near(x) { if (typeof x === \"symbol\") return x; x = \"\" + x; return x === \"length\" || +x > 16 ? \"far\" : x; }",
    "function nonan(x) { try { var n = +x; } catch (e) { return x; } return n !== n ? 0 : x; }",
    "function grow(b, n) { return b.resize && b.resizable ? b.resize(n) : 0; }",
    "function small(x) { return typeof x === \"number\" && x > 64 ? 64 : x; }",
    "function bytes(b) { try { var d = new DataView(b), r = []; for (var i = 0; i < d.byteLength; i++) r.push(d.getUint8(i)); return r.join(); } catch (e) { return e.constructor.name; } }",
    "function shown(m) { return m === null ? m : [m.index, m.length, m[0], m[1], m[2], m.groups === undefined ? \"none\" : Object.keys(m.groups), m.groups && m.groups.n, m.indices === undefined ? \"none\" : m.indices[0]]; }",
];

fn form(operator: usize) -> Form {
    match OPERATORS[operator] {
        "unary -" | "unary +" | "!" | "~" | "typeof" | "void" => Form::Prefix,
        "prefix ++" | "prefix --" | "postfix ++" | "postfix --" => Form::Update,
        "?:" => Form::Conditional,
        name if name.ends_with('=')
            && !matches!(name, "<=" | ">=" | "==" | "!=" | "===" | "!==") =>
        {
            Form::Assign
        }
        _ => Form::Binary,
    }
}

/// How many operands the operator at `operator` of [`OPERATORS`] takes edge values as.
pub fn operands(operator: usize) -> usize {
    match form(operator) {
        Form::Prefix | Form::Update => 1,
        Form::Binary | Form::Assign | Form::Conditional => 2,
    }
}

/// The expression that applies the operator at `operator` to `left` and `right`.
fn apply(operator: usize, left: &str, right: &str) -> String {
    let name = OPERATORS[operator];
    match form(operator) {
        Form::Binary => format!("(({left}) {name} ({right}))"),
        Form::Prefix => format!("({} ({left}))", name.trim_start_matches("unary ")),
        Form::Assign => format!("(t = ({left}), [t {name} ({right}), t])"),
        Form::Conditional => format!("(({left}) ? ({right}) : \"else\")"),
        Form::Update => match name.split_once(' ').expect("an update has a side") {
            ("prefix", sign) => format!("(t = ({left}), [{sign}t, t])"),
            (_, sign) => format!("(t = ({left}), [t{sign}, t])"),
        },
    }
}

/// Whether `pattern` compiles with `flags`, as a literal's must.
fn compiles(pattern: &str, flags: &str) -> bool {
    let flags: Vec<u16> = flags.encode_utf16().collect();
    let Ok(flags) = Flags::parse(&flags) else {
        return false;
    };
    let pattern: Vec<u16> = pattern.encode_utf16().collect();
    let mut budget = Budget {
        fuel: u64::MAX,
        memory: u64::MAX,
    };
    matches!(Program::compile(&pattern, flags, &mut budget), Ok(Ok(_)))
}

/// The statement `body`, with what it throws printed.
fn guarded(body: &str) -> String {
    format!("try {{ {body} }} catch (e) {{ out(e); }}")
}

/// SplitMix64.
pub struct Rng(u64);

impl Rng {
    /// A generator that starts from `seed`.
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    /// The next 64 bits.
    pub fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number below `n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.bits() % n as u64) as usize
    }

    /// True `percent` times of a hundred.
    pub fn chance(&mut self, percent: u64) -> bool {
        self.bits() % 100 < percent
    }

    /// One of `items`.
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

/// A generated program.
pub struct Generated {
    /// Its statements, in order: each stands on its own, so that a program without some
    /// of them is still a program.
    pub statements: Vec<String>,
    /// The operands the program's table of edge values gives operators: the index of an
    /// operator in [`OPERATORS`], the index of an edge value in [`EDGES`], and which
    /// operand the value is, 0 or 1.
    pub reached: BTreeSet<(usize, usize, usize)>,
}

impl Generated {
    /// The program's text.
    pub fn source(&self) -> String {
        self.statements.join("\n")
    }
}

struct Generator {
    rng: Rng,
    /// The names an expression reads.
    names: Vec<String>,
    /// Those of `names` an expression assigns.
    assignable: Vec<String>,
    /// The objects and the arrays statements change: never assigned, so each stays one.
    objects: Vec<String>,
    arrays: Vec<String>,
    /// How many functions are declared: `f0`, `f1`, and so on. A function's body calls
    /// the ones declared before it, so no call recurses.
    functions: usize,
    /// Whether expressions may call functions and read properties: not in a getter, which
    /// a read of its own property would run again without end.
    calls: bool,
    /// Whether expressions are in a function, where `arguments` is, and in a strict one,
    /// where `this` is not the global object.
    function: Option<bool>,
    /// What the next name made is numbered.
    next: usize,
    /// What the next statement of [`Generator::dynamic`] numbers its names.
    dynamic: usize,
}

impl Generator {
    fn edge(&mut self) -> String {
        (*self.rng.pick(EDGES)).to_string()
    }

    fn leaf(&mut self) -> String {
        match self.rng.below(10) {
            0..=3 => self.edge(),
            4 => (self.rng.below(12) as i64 - 3).to_string(),
            5 => {
                let strings = ["\"a\"", "\"b\"", "\"length\"", "\"0\"", "\"1\""];
                (*self.rng.pick(&strings)).to_string()
            }
            6 if self.function == Some(true) => "this".to_string(),
            6 if self.function.is_some() => "arguments".to_string(),
            _ if self.names.is_empty() => self.edge(),
            _ => self.rng.pick(&self.names).clone(),
        }
    }

    /// An expression at most `depth` operators deep.
    fn expr(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.chance(25) {
            return self.leaf();
        }
        let d = depth - 1;
        match self.rng.below(if self.calls { 11 } else { 6 }) {
            0..=2 => {
                let operator = *self.rng.pick(BINARY);
                format!("({} {operator} {})", self.expr(d), self.expr(d))
            }
            3 => format!("({} {})", *self.rng.pick(PREFIX), self.expr(d)),
            4 => format!("({} ? {} : {})", self.expr(d), self.expr(d), self.expr(d)),
            5 if self.rng.chance(50) => format!("[{}, {}]", self.expr(d), self.expr(d)),
            5 => format!("({{ a: {}, b: {} }})", self.expr(d), self.expr(d)),
            6 => {
                let mut call = String::new();
                for part in self.rng.pick(CALLS).split_inclusive('@') {
                    match part.strip_suffix('@') {
                        Some(before) => call = call + before + &self.expr(d),
                        None => call += part,
                    }
                }
                call
            }
            7 if self.functions > 0 => {
                let function = format!("f{}", self.rng.below(self.functions));
                let (a, b) = (self.expr(d), self.expr(d));
                match self.rng.below(6) {
                    0 => format!("{function}.call({a}, {b})"),
                    1 => format!("{function}.apply({a}, [{b}, {a}])"),
                    2 => format!("{function}.bind({a}, {b})({a})"),
                    3 => format!("new {function}({a}, {b})"),
                    _ => format!("{function}({a}, {b})"),
                }
            }
            8 => {
                let property = *self.rng.pick(PROPERTIES);
                match self.rng.below(5) {
                    0 if !self.objects.is_empty() => {
                        format!("{}.{property}", self.rng.pick(&self.objects))
                    }
                    1 if !self.objects.is_empty() => {
                        format!("{}[{}]", self.rng.pick(&self.objects).clone(), self.expr(d))
                    }
                    2 if !self.arrays.is_empty() => {
                        format!("{}[{}]", self.rng.pick(&self.arrays), self.rng.below(8))
                    }
                    3 if !self.arrays.is_empty() => {
                        format!("{}.length", self.rng.pick(&self.arrays))
                    }
                    _ => format!("({}).{property}", self.expr(d)),
                }
            }
            9 if !self.assignable.is_empty() => {
                let name = self.rng.pick(&self.assignable).clone();
                format!("({name} = cap({}))", self.expr(d))
            }
            _ => self.leaf(),
        }
    }

    fn boolean(&mut self) -> bool {
        self.rng.chance(50)
    }

    /// A statement that changes or prints an object.
    fn object(&mut self) -> String {
        let object = self.rng.pick(&self.objects).clone();
        let property = *self.rng.pick(PROPERTIES);
        match self.rng.below(13) {
            0 | 1 => format!("{object}.{property} = {};", self.expr(3)),
            2 => format!("{object}[{}] = {};", self.expr(2), self.expr(2)),
            3 => format!("out(delete {object}.{property});"),
            4 => format!(
                "Object.defineProperty({object}, \"{property}\", {{ value: {}, writable: {}, enumerable: {}, configurable: {} }});",
                self.expr(2),
                self.boolean(),
                self.boolean(),
                self.boolean()
            ),
            5 => {
                self.calls = false;
                let value = self.expr(2);
                self.calls = true;
                format!(
                    "Object.defineProperty({object}, \"{property}\", {{ get: function () {{ return {value}; }}, enumerable: {}, configurable: {} }});",
                    self.boolean(),
                    self.boolean()
                )
            }
            6 => {
                let fix = ["freeze", "seal", "preventExtensions"];
                format!("Object.{}({object});", *self.rng.pick(&fix))
            }
            7 => format!(
                "Object.setPrototypeOf({object}, {});",
                self.rng.pick(&self.objects)
            ),
            8 => format!(
                "(function () {{ \"use strict\"; {object}.{property} = {}; }})();",
                self.expr(2)
            ),
            9 => format!("for (var k in {object}) out(k);"),
            10 => format!("out(Object.getOwnPropertyDescriptor({object}, \"{property}\"));"),
            11 => format!("out(Object.assign({{}}, {object}, {}));", self.expr(2)),
            _ => format!(
                "out({object}, Object.keys({object}), Object.getOwnPropertyNames({object}));"
            ),
        }
    }

    /// A statement that changes or prints an array.
    fn array(&mut self) -> String {
        let array = self.rng.pick(&self.arrays).clone();
        let index = self.rng.below(8);
        let (i, j) = (self.rng.below(6) as i64 - 2, self.rng.below(6) as i64 - 1);
        match self.rng.below(32) {
            0 => format!("out({array}.push(flat({})));", self.expr(3)),
            1 => format!(
                "out({array}.push(flat({}), flat({})));",
                self.expr(2),
                self.expr(2)
            ),
            2 => format!("{array}[{index}] = flat({});", self.expr(3)),
            3 => format!("{array}.length = {index};"),
            4 => format!("out(delete {array}[{index}]);"),
            5 => format!("{array}[near({})] = flat({});", self.expr(2), self.expr(2)),
            6 => format!("out({array}.join(), Object.keys({array}));"),
            7 => {
                let x = self.expr(2);
                format!(
                    "out({array}.indexOf({x}), {array}.lastIndexOf({x}, {i}), {array}.includes({x}, {j}));"
                )
            }
            8 => format!(
                "out({array}.slice({i}, {}), {array}.at({}));",
                self.expr(1),
                self.expr(1)
            ),
            9 => format!(
                "out({array}.splice({i}, {j}, flat({})), {array});",
                self.expr(2)
            ),
            10 => format!(
                "out({array}.concat([flat({})], flat({}), {array}));",
                self.expr(2),
                self.expr(2)
            ),
            11 => format!("out({array}.reverse(), {array}.toReversed());"),
            12 => format!("out({array}.sort(), {array}.length);"),
            13 => format!(
                "out({array}.sort(function (x, y) {{ return (x > y) - (x < y); }}), {array}.toSorted(function (x, y) {{ return {}; }}));",
                self.expr(1)
            ),
            14 => format!("out({array}.with({i}, flat({})));", self.expr(2)),
            15 => format!(
                "out({array}.toSpliced({i}, {j}, flat({}), 7));",
                self.expr(2)
            ),
            16 => format!("out({array}.fill(flat({}), {i}, {j}));", self.expr(2)),
            17 => format!(
                "out({array}.copyWithin({i}, {j}), {array}.copyWithin({j}, {i}, {}));",
                self.expr(1)
            ),
            18 => format!(
                "out({array}.flat(), [{array}, [{array}, [flat({})]]].flat({}).length, {array}.flatMap(function (v, k) {{ return [v, k]; }}));",
                self.expr(1),
                self.rng.below(4)
            ),
            19 => format!(
                "out({array}.map(function (v, k) {{ return [typeof v, k, {}]; }}), {array}.filter(function (v, k) {{ return {}; }}));",
                self.expr(1),
                self.expr(1)
            ),
            20 => format!(
                "out({array}.reduce(function (s, v, k) {{ return s + k; }}, 0), {array}.reduceRight(function (s, v) {{ return s + typeof v; }}, \"\"));"
            ),
            21 => format!(
                "out({array}.every(function (v) {{ return {}; }}), {array}.some(function (v) {{ return v === {}; }}));",
                self.expr(1),
                self.expr(1)
            ),
            22 => {
                let x = self.expr(1);
                format!(
                    "out({array}.find(function (v) {{ return v == {x}; }}), {array}.findIndex(function (v) {{ return v == {x}; }}), {array}.findLast(function (v, k) {{ return k; }}), {array}.findLastIndex(Boolean));"
                )
            }
            23 => format!(
                "out({array}.shift(), {array}.pop(), {array}.unshift(flat({}), 1), {array});",
                self.expr(2)
            ),
            24 => format!(
                "out([...{array}.keys()], [...{array}.entries()].length, Array.from({array}, function (v) {{ return typeof v; }}), [...{array}.values()].length);"
            ),
            25 => format!(
                "out(Array.of(flat({}), {i}), Array.from({{ length: {index}, 0: flat({}) }}), Array.from(String({})));",
                self.expr(2),
                self.expr(2),
                self.expr(1)
            ),
            26 => format!(
                "out({array}.join(cap(String({}))), String({array}));",
                self.expr(1)
            ),
            27 => format!(
                "var al = {{ 0: flat({}), 2: flat({}), length: {index} }}; out(Array.prototype.push.call(al, 1), Array.prototype.join.call(al), Array.prototype.indexOf.call(al, 1), Array.prototype.map.call(al, function (v) {{ return typeof v; }}));",
                self.expr(2),
                self.expr(2)
            ),
            28 => format!(
                "out(Array.isArray({array}), Array.prototype.slice.call(String({}), {i}));",
                self.expr(1)
            ),
            29 => format!(
                "for (var k in {array}) {{ out(k); if (k > 3) break; }} out({array}.lastIndexOf(flat({})));",
                self.expr(1)
            ),
            30 => format!("out({array}.entries().next(), {array}.keys().next().value);"),
            _ => format!("out({array}, {array}.length);"),
        }
    }

    /// A `Map`, a `Set`, a `WeakMap` and `groupBy` over values the program has: the order
    /// of entries, SameValueZero keys, entries added while walking, and the set methods.
    fn collection(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        let (a, b, c, d, e) = (
            self.expr(1),
            self.expr(1),
            self.expr(1),
            self.expr(1),
            self.expr(1),
        );
        let key = match self.objects.is_empty() {
            true => "{}".to_string(),
            false => self.rng.pick(&self.objects).clone(),
        };
        let body = match self.rng.below(5) {
            0 => format!(
                "var m{n} = new Map([[{a}, flat({b})], [{c}, flat({d})]]); m{n}.set({e}, 1).set({a}, 2); \
                 out(m{n}.size, m{n}.get({c}), m{n}.has({e}), m{n}.delete({c}), [...m{n}.keys()].map(flat), [...m{n}.values()].map(flat)); \
                 var w{n} = 0; m{n}.forEach(function (v, k, m) {{ if (++w{n} < 4) m.set(\"k\" + w{n}, v); out(flat(k), flat(v)); }}); \
                 out([...m{n}.entries()].length, m{n}.get(NaN), m{n}.get(-0));"
            ),
            1 => format!(
                "var s{n} = new Set([{a}, {b}, {c}, {a}]); out(s{n}.size, [...s{n}].map(flat), s{n}.has({d})); \
                 out([...s{n}.union(new Set([{d}]))].map(flat), [...s{n}.intersection(new Set([{a}, {d}]))].map(flat), \
                 [...s{n}.difference(new Set([{b}]))].map(flat), [...s{n}.symmetricDifference(new Set([{c}, {e}]))].map(flat)); \
                 out(s{n}.isSubsetOf(new Set([{a}, {b}, {c}, {d}])), s{n}.isSupersetOf(new Set([{a}])), s{n}.isDisjointFrom(new Set([{e}])), \
                 s{n}.union(new Map([[{d}, 1]])).size);"
            ),
            2 => format!(
                "var s{n} = new Set([{a}, {b}, {c}]), w{n} = 0; for (var v of s{n}) {{ if (++w{n} > 6) break; out(flat(v)); \
                 s{n}.delete(v); if (w{n} < 3) s{n}.add(\"x\" + w{n}); }} out([...s{n}].map(flat), s{n}.size); \
                 var it{n} = s{n}.entries(); s{n}.clear(); out(it{n}.next().done, [...new Set(String({d}).length ? [] : [{e}])].length);"
            ),
            3 => format!(
                "out(Object.groupBy([{a}, {b}, {c}, {d}], function (v, k) {{ return typeof v; }}), \
                 [...Map.groupBy([{a}, {b}, {c}], function (v) {{ return v === {e}; }})].map(function (e) {{ return [e[0], e[1].length]; }}));"
            ),
            _ => format!(
                "var wm{n} = new WeakMap([[{key}, flat({a})]]), ws{n} = new WeakSet([{key}]); wm{n}.set({{}}, 1); \
                 out(wm{n}.get({key}), wm{n}.has({key}), wm{n}.has({{}}), ws{n}.has({key}), wm{n}.delete({key}), wm{n}.get({key}), \
                 ws{n}.delete({key}), ws{n}.has({key})); wm{n}.set({b}, 1);"
            ),
        };
        guarded(&body)
    }

    /// A generator stepped through iterator helpers, each closing it where ECMA-262 says.
    fn helpers(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        let (a, b, c, d) = (self.expr(1), self.expr(1), self.expr(1), self.expr(1));
        let take = self.rng.below(4);
        let body = format!(
            "function* H{n}() {{ try {{ yield {a}; yield {b}; yield {c}; yield {d}; }} finally {{ out(\"closed{n}\"); }} }} \
             out(H{n}().map(function (v, k) {{ return [flat(v), k]; }}).toArray()); \
             out(H{n}().filter(function (v) {{ return v; }}).take({take}).toArray(), H{n}().drop({take}).toArray().length); \
             out(H{n}().flatMap(function (v) {{ return [flat(v), \"x\"]; }}).take(3).toArray()); \
             out(H{n}().reduce(function (s, v) {{ return s + typeof v; }}, \"\"), H{n}().some(function (v) {{ return v === {c}; }}), \
             H{n}().every(Boolean), H{n}().find(function (v) {{ return typeof v === \"number\"; }})); \
             H{n}().forEach(function (v) {{ out(\"each\", flat(v)); }}); \
             out(Iterator.from({{ next: function () {{ return {{ done: true }}; }} }}).toArray(), Iterator.from([{a}, {b}]).map(flat).toArray());"
        );
        guarded(&body)
    }

    /// A proxy that logs its traps, over an object or an array of the program, through an
    /// operation; or one whose trap breaks an invariant.
    fn proxy(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        let target = match (
            self.rng.below(2),
            self.objects.is_empty(),
            self.arrays.is_empty(),
        ) {
            (0, false, _) | (_, false, true) => self.rng.pick(&self.objects).clone(),
            (_, _, false) => self.rng.pick(&self.arrays).clone(),
            _ => "{}".to_string(),
        };
        let property = *self.rng.pick(PROPERTIES);
        let handler = format!(
            "var log{n} = []; function L{n}(name) {{ return function (t, k) {{ log{n}.push(name + \" \" + String(k)); \
             return Reflect[name].apply(null, arguments); }}; }} \
             var p{n} = new Proxy({target}, {{ get: L{n}(\"get\"), set: L{n}(\"set\"), has: L{n}(\"has\"), \
             deleteProperty: L{n}(\"deleteProperty\"), defineProperty: L{n}(\"defineProperty\"), \
             getOwnPropertyDescriptor: L{n}(\"getOwnPropertyDescriptor\"), ownKeys: L{n}(\"ownKeys\") }});"
        );
        let operation = match self.rng.below(12) {
            0 => format!("p{n}.{property}"),
            1 => format!("\"{property}\" in p{n}"),
            2 => format!("p{n}.{property} = flat({})", self.expr(2)),
            3 => format!("delete p{n}.{property}"),
            4 => format!("Object.keys(p{n})"),
            5 => format!("JSON.stringify(p{n})"),
            6 => format!("Object.assign({{}}, p{n})"),
            7 => format!("({{ ...p{n} }})"),
            8 => format!("Object.entries(p{n}).length"),
            // A target whose `length` an edge value set would be walked for minutes, logging
            // each step: such a walk is left out, after its length is read.
            9 => format!(
                "Array.prototype.indexOf.call(p{n}.length > 64 ? [] : p{n}, {})",
                self.expr(1)
            ),
            10 => format!("Array.prototype.join.call(p{n}.length > 64 ? [] : p{n})"),
            _ => {
                let breaking = format!(
                    "new Proxy(Object.freeze({{ a: 1 }}), {{ get: function () {{ return {}; }}, has: function () {{ return false; }}, \
                     ownKeys: function () {{ return [\"b\"]; }} }})",
                    self.expr(1)
                );
                let operation = ["x.a", "\"a\" in x", "Object.keys(x)", "Reflect.ownKeys(x)"]
                    [self.rng.below(4)];
                return guarded(&format!("var x = {breaking}; out({operation});"));
            }
        };
        guarded(&format!(
            "{handler} var r{n} = {operation}; out(r{n}, log{n});"
        ))
    }

    /// A weak reference and a finalization registry over an object that dies in a cycle
    /// and one the program keeps, with `gc()` run before what tells them apart.
    fn weak(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        let kept = match self.objects.is_empty() {
            true => "Object".to_string(),
            false => self.rng.pick(&self.objects).clone(),
        };
        let (a, b) = (self.expr(1), self.expr(2));
        let body = format!(
            "var f{n} = new FinalizationRegistry(function (held) {{ out(\"fin{n}\", flat(held)); }}); \
             var w{n} = (function () {{ var t = {{ v: {a} }}; t.self = t; f{n}.register(t, {b}); return new WeakRef(t); }})(); \
             var x{n} = new WeakRef({kept}); f{n}.register({kept}, 1, {kept}); out(f{n}.unregister({kept}), f{n}.unregister({{}})); \
             gc(); gc(); out(typeof w{n}.deref(), x{n}.deref() === {kept});"
        );
        guarded(&body)
    }

    /// An `ArrayBuffer`, resizable or not, or a `SharedArrayBuffer`, and a `DataView` over
    /// it: stores and loads of every type in both byte orders, resizes, slices, transfers,
    /// and a buffer detached or shrunk by a conversion in the middle of a store. Every length
    /// a program gives is at most 64, through `small`.
    fn buffer(&mut self) -> String {
        const TYPES: &[&str] = &[
            "Int8",
            "Uint8",
            "Int16",
            "Uint16",
            "Int32",
            "Uint32",
            "Float16",
            "Float32",
            "Float64",
            "BigInt64",
            "BigUint64",
        ];
        let n = self.next;
        self.next += 1;
        let (value, index, length) = (self.expr(1), self.expr(1), self.expr(1));
        // The bits of a NaN stored are the engine's to choose: none is stored.
        let value = format!("nonan({value})");
        let kind = *self.rng.pick(TYPES);
        let other = *self.rng.pick(TYPES);
        let little = self.boolean();
        let (len, max, offset) = (
            self.rng.below(17),
            16 + self.rng.below(17),
            self.rng.below(9),
        );
        // A view that tracks a resizable buffer starts at 0: official QuickJS throws a
        // `RangeError` where one that starts past the buffer's end is out of bounds, which
        // ECMA-262 makes a `TypeError`.
        let (options, offset) = match self.rng.below(3) {
            0 => (String::new(), offset),
            _ => (format!(", {{ maxByteLength: {max} }}"), 0),
        };
        let make = match self.rng.below(4) {
            0 => format!("new SharedArrayBuffer({len}{options})"),
            _ => format!("new ArrayBuffer({len}{options})"),
        };
        let setup = format!(
            "var b{n} = {make}, d{n} = new DataView(b{n}, {offset} > b{n}.byteLength ? 0 : {offset});"
        );
        let body = match self.rng.below(7) {
            0 => format!(
                "d{n}.set{kind}(small({index}), {value}, {little}); \
                 out(d{n}.get{kind}(small({index}), {little}), d{n}.get{other}(0, {}), bytes(b{n}));",
                !little
            ),
            1 => format!(
                "d{n}.set{kind}(0, {value}); grow(b{n}, small({length})); \
                 out(b{n}.byteLength, d{n}.byteLength, d{n}.byteOffset, bytes(b{n})); out(d{n}.get{kind}(0));"
            ),
            2 => format!(
                "d{n}.set{kind}(0, {value}); var s{n} = b{n}.slice({index}, small({length})); \
                 out(s{n}.byteLength, Object.prototype.toString.call(s{n}), bytes(s{n}), bytes(b{n}));"
            ),
            // Within the maximum: official QuickJS throws a `TypeError` for a resizable
            // buffer's transfer past it, which ECMA-262 makes a `RangeError`.
            3 => format!(
                "d{n}.set{kind}(0, {value}); var t{n} = b{n}.transfer{}({}); \
                 out(b{n}.detached, b{n}.byteLength, t{n}.byteLength, t{n}.resizable, t{n}.maxByteLength, bytes(t{n})); \
                 out(d{n}.byteLength, d{n}.byteOffset); out(d{n}.get{kind}(0));",
                if self.boolean() { "" } else { "ToFixedLength" },
                match self.rng.below(17) {
                    16 => String::new(),
                    len => len.to_string(),
                }
            ),
            4 => format!(
                "d{n}.set{kind}(0, {{ valueOf: function () {{ b{n}.transfer ? b{n}.transfer() : 0; return 1; }} }}); \
                 out(b{n}.byteLength, d{n}.byteLength, bytes(b{n}));"
            ),
            5 => format!(
                "d{n}.set{kind}({index}, {{ valueOf: function () {{ grow(b{n}, b{n}.resize ? 1 : small({length})); return 1n; }} }}); \
                 out(b{n}.byteLength, d{n}.byteLength, bytes(b{n}));"
            ),
            _ => format!(
                "out(b{n}.byteLength, b{n}.maxByteLength, b{n}.resizable, b{n}.growable, b{n}.detached, \
                 ArrayBuffer.isView(d{n}), ArrayBuffer.isView(b{n}), d{n}.buffer === b{n}); \
                 out(new DataView(b{n}, small({index}), small({length})).byteLength);"
            ),
        };
        guarded(&format!("{setup} {body}"))
    }

    /// A typed array of any kind, over a fixed, resizable or shared buffer: stores with
    /// each kind's conversion, its methods, keys that are numbers' texts or not, copies to
    /// another kind, and a buffer shrunk, grown or detached in the middle of a method.
    fn typed(&mut self) -> String {
        const KINDS: &[&str] = &[
            "Int8Array",
            "Uint8Array",
            "Uint8ClampedArray",
            "Int16Array",
            "Uint16Array",
            "Int32Array",
            "Uint32Array",
            "Float16Array",
            "Float32Array",
            "Float64Array",
            "BigInt64Array",
            "BigUint64Array",
        ];
        let n = self.next;
        self.next += 1;
        let kind = *self.rng.pick(KINDS);
        let other = *self.rng.pick(KINDS);
        let big = kind.starts_with("Big");
        let [a, b, c, v] = [0; 4].map(|_| {
            let value = self.expr(1);
            // A kind of BigInts is mostly given BigInts, so that more than its errors run.
            match big && self.rng.chance(70) {
                true => format!(
                    "BigInt.asIntN(64, BigInt(typeof ({value}) === \"bigint\" ? {value} : 3))"
                ),
                false => format!("nonan({value})"),
            }
        });
        let index = self.expr(1);
        let last_index_of = match kind {
            "Int8Array" => "\"not asked\"".to_string(),
            _ => format!("t{n}.lastIndexOf({b})"),
        };
        let key = *self.rng.pick(&[
            "\"-0\"",
            "\"1.5\"",
            "\"01\"",
            "\"1e1\"",
            "-1",
            "1",
            "\"1\"",
            "4294967296",
            "\"Infinity\"",
        ]);
        let (len, max) = (2 + self.rng.below(6), 8 + self.rng.below(9));
        let buffer = match self.rng.below(4) {
            0 => format!(
                "new ArrayBuffer({len} * {kind}.BYTES_PER_ELEMENT, {{ maxByteLength: {max} * {kind}.BYTES_PER_ELEMENT }})"
            ),
            1 => format!(
                "new SharedArrayBuffer({len} * {kind}.BYTES_PER_ELEMENT, {{ maxByteLength: {max} * {kind}.BYTES_PER_ELEMENT }})"
            ),
            _ => format!("new ArrayBuffer({len} * {kind}.BYTES_PER_ELEMENT)"),
        };
        let setup = format!(
            "var b{n} = {buffer}, t{n} = new {kind}(b{n}); t{n}.set([{a}, {b}, {c}].slice(0, t{n}.length)); \
             function show{n}(t) {{ try {{ return [t.length, Array.from(t)]; }} catch (e) {{ return e; }} }}"
        );
        let body = match self.rng.below(11) {
            0 => format!(
                "t{n}[small({index})] = {v}; t{n}[{key}] = {v}; out(show{n}(t{n}), t{n}[{key}], {key} in t{n}, Object.keys(t{n}), \
                 Reflect.defineProperty(t{n}, {key}, {{ value: {v} }}), delete t{n}[{key}], Object.getOwnPropertyDescriptor(t{n}, {key}));"
            ),
            1 => format!(
                "out(t{n}.at(-1), t{n}.indexOf({a}), {last_index_of}, t{n}.includes({c}), t{n}.join(\"|\"), \
                 show{n}(t{n}.with(0, {v})), show{n}(t{n}.toReversed()), show{n}(t{n}.toSorted()), [...t{n}.entries()].length);"
            ),
            2 => format!(
                "out(show{n}(t{n}.map(function (x, i) {{ return i % 2 ? x : {v}; }})), show{n}(t{n}.filter(function (x) {{ return x == {a}; }})), \
                 t{n}.reduce(function (s, x) {{ return s + \",\" + x; }}, \"\"), t{n}.findLast(function (x) {{ return x == {b}; }}), \
                 t{n}.findIndex(function (x) {{ return x == {c}; }}), t{n}.every(function (x) {{ return x == x; }}));"
            ),
            3 => format!(
                "t{n}.fill({v}, small({index})); t{n}.reverse(); t{n}.copyWithin(1, 0); out(show{n}(t{n}), show{n}(t{n}.subarray(1)), show{n}(t{n}.slice(-2)));"
            ),
            4 => format!(
                "var o{n} = new {other}(t{n}.length + 1); o{n}.set(t{n}, 1); out(show{n}(o{n}), show{n}(new {other}(t{n})), show{n}({kind}.from([{a}, {b}])), show{n}({kind}.of({c})));"
            ),
            5 => format!(
                "out(show{n}(t{n}.map(function (x, i) {{ if (i === 0) grow(b{n}, b{n}.resize ? {kind}.BYTES_PER_ELEMENT : {max} * {kind}.BYTES_PER_ELEMENT); return x; }})), show{n}(t{n}), t{n}.byteLength, t{n}.byteOffset);"
            ),
            6 => format!(
                "t{n}.fill({{ valueOf: function () {{ b{n}.transfer ? b{n}.transfer() : 0; return 1; }} }}); out(show{n}(t{n}), t{n}.byteLength);"
            ),
            7 => format!(
                "t{n}.sort(function (x, y) {{ return x < y ? 1 : x > y ? -1 : 0; }}); out(show{n}(t{n})); \
                 grow(b{n}, b{n}.resize ? {kind}.BYTES_PER_ELEMENT : {max} * {kind}.BYTES_PER_ELEMENT); out(show{n}(t{n}), t{n}[0], t{n}[1], 1 in t{n});"
            ),
            8 => format!(
                "var s{n} = new {kind}(b{n}, {kind}.BYTES_PER_ELEMENT); var f{n} = new {kind}(b{n}, 0, 1); grow(b{n}, small({index})); \
                 out(show{n}(s{n}), show{n}(f{n}), s{n}.byteOffset, f{n}.length, Object.isExtensible(t{n}));"
            ),
            9 => format!(
                "[function () {{ return Atomics.add(t{n}, small({index}), {a}); }}, function () {{ return Atomics.sub(t{n}, 0, {b}); }}, \
                 function () {{ return Atomics.and(t{n}, 1, {c}); }}, function () {{ return Atomics.or(t{n}, 0, {v}); }}, \
                 function () {{ return Atomics.xor(t{n}, 1, {a}); }}, function () {{ return Atomics.exchange(t{n}, 0, {b}); }}, \
                 function () {{ return Atomics.compareExchange(t{n}, 0, {c}, {v}); }}, function () {{ return Atomics.load(t{n}, {key}); }}, \
                 function () {{ return Atomics.store(t{n}, 1, {v}); }}, function () {{ return Atomics.notify(t{n}, 0, {index}); }}, \
                 function () {{ return JSON.stringify(Atomics.waitAsync(t{n}, 0, {a}, 0)); }}, \
                 function () {{ return Atomics.isLockFree({kind}.BYTES_PER_ELEMENT); }}].forEach(function (f) {{ \
                 try {{ out(f()); }} catch (e) {{ out(e); }} }}); out(show{n}(t{n}));"
            ),
            _ => format!(
                "var k{n} = []; for (var p in t{n}) k{n}.push(p); out(k{n}, Object.prototype.toString.call(t{n}), t{n}[Symbol.toStringTag], \
                 {kind}.BYTES_PER_ELEMENT, t{n}.toString(), String(t{n}.toLocaleString()).length > 0);"
            ),
        };
        guarded(&format!("{setup} {body}"))
    }

    /// A pattern of a few pieces, as a literal writes it.
    fn pattern(&mut self) -> String {
        let mut pieces: Vec<&str> = Vec::new();
        for _ in 0..1 + self.rng.below(5) {
            let piece = *self.rng.pick(PATTERN_PIECES);
            match piece.starts_with("(?<")
                && !piece.starts_with("(?<=")
                && !piece.starts_with("(?<!")
                && pieces.contains(&piece)
            {
                true => pieces.push("(a)"),
                false => pieces.push(piece),
            }
        }
        pieces.concat()
    }

    /// A statement over a generated regular expression: `exec` twice with `lastIndex`, or
    /// one of `String.prototype`'s methods of regular expressions. Seldom the expression is
    /// a literal, and only of a pattern that compiles: a wrong one would make the whole
    /// program an early error, where `new RegExp` throws a `SyntaxError` the program prints.
    fn regexp(&mut self) -> String {
        let (pattern, flags) = (self.pattern(), *self.rng.pick(PATTERN_FLAGS));
        let made = match self.rng.chance(3) && compiles(&pattern, flags) {
            true => format!("/{}/{flags}", pattern.replace('/', "\\/")),
            false => format!(
                "new RegExp(\"{}\", \"{flags}\")",
                pattern.replace('\\', "\\\\")
            ),
        };
        let input = *self.rng.pick(PATTERN_INPUTS);
        match self.rng.below(7) {
            0 | 1 => format!(
                "t = {made}; t.lastIndex = {}; out(shown(t.exec({input})), t.lastIndex, shown(t.exec({input})), t.lastIndex, t.test({input}), t.source, t.flags);",
                self.rng.below(4)
            ),
            2 => format!(
                "out({input}.replace({made}, {}));",
                self.rng.pick(REPLACEMENTS)
            ),
            3 => format!(
                "out({input}.replaceAll({made}, {}));",
                self.rng.pick(REPLACEMENTS)
            ),
            4 => format!("out({input}.split({made}, {}));", self.rng.below(5)),
            5 => format!("out({input}.match({made}), {input}.search({made}));"),
            _ => format!(
                "t = {input}.matchAll({made}); out(shown(t.next().value), shown(t.next().value), t.next().done);"
            ),
        }
    }

    /// One statement that prints what it throws.
    fn simple(&mut self) -> String {
        let body = match self.rng.below(15) {
            13 | 14 => self.regexp(),
            0..=2 => format!("out({});", self.expr(3)),
            3 if !self.assignable.is_empty() => {
                let name = self.rng.pick(&self.assignable).clone();
                format!("{name} = cap({});", self.expr(3))
            }
            4 if !self.assignable.is_empty() => {
                let name = self.rng.pick(&self.assignable).clone();
                let operator = *self.rng.pick(ASSIGN);
                format!("{name} {operator} {}; {name} = cap({name});", self.expr(3))
            }
            5 if !self.assignable.is_empty() => {
                let name = self.rng.pick(&self.assignable).clone();
                let update = ["out({}++);", "out({}--);", "out(++{});", "out(--{});"];
                self.rng.pick(&update).replace("{}", &name)
            }
            6..=8 if !self.objects.is_empty() => self.object(),
            9 | 10 if !self.arrays.is_empty() => self.array(),
            _ => {
                let shown: Vec<String> = (0..3).map(|_| self.leaf()).collect();
                format!("out({});", shown.join(", "))
            }
        };
        guarded(&body)
    }

    /// A name no other has, which expressions read while `body` is generated.
    fn counter<T>(&mut self, body: impl FnOnce(&mut Generator, &str) -> T) -> T {
        let name = format!("i{}", self.next);
        self.next += 1;
        self.names.push(name.clone());
        let made = body(self, &name);
        self.names.pop();
        made
    }

    /// A statement that holds others: a branch, a loop, a switch, or a `try` with a
    /// `finally`.
    fn compound(&mut self) -> String {
        let count = 1 + self.rng.below(4);
        let body = match self.rng.below(7) {
            0 => format!(
                "if ({}) {{ {} }} else {{ {} }}",
                self.expr(2),
                self.simple(),
                self.simple()
            ),
            1 => self.counter(|g, i| {
                let leave = if g.boolean() { "break" } else { "continue" };
                format!(
                    "for (var {i} = 0; {i} < {count}; {i}++) {{ {} if ({}) {leave}; {} }}",
                    g.simple(),
                    g.expr(2),
                    g.simple()
                )
            }),
            2 => self.counter(|g, i| {
                format!(
                    "var {i} = 0; while ({i} < {count}) {{ {i}++; {} }}",
                    g.simple()
                )
            }),
            3 => self.counter(|g, i| {
                format!(
                    "var {i} = 0; do {{ {i}++; {} }} while ({i} < {count} && {});",
                    g.simple(),
                    g.expr(1)
                )
            }),
            4 => format!(
                "switch ({}) {{ case {}: {} break; case {}: {} default: {} }}",
                self.expr(1),
                self.expr(1),
                self.simple(),
                self.expr(1),
                self.simple(),
                self.simple()
            ),
            5 => {
                return format!(
                    "try {{ {} throw {}; }} catch (e) {{ out(e); }} finally {{ {} }}",
                    self.simple(),
                    self.expr(2),
                    self.simple()
                );
            }
            _ => self.counter(|g, i| {
                g.counter(|g, j| {
                    format!(
                        "outer: for (var {i} = 0; {i} < 3; {i}++) {{ for (var {j} = 0; {j} < 3; {j}++) {{ if ({}) continue outer; if ({}) break outer; {} }} }}",
                        g.expr(2),
                        g.expr(2),
                        g.simple()
                    )
                })
            }),
        };
        guarded(&body)
    }

    /// A function, and a statement that calls it.
    fn function(&mut self) -> [String; 2] {
        let n = self.functions;
        let strict = self.rng.chance(40);
        let (a, b, c, d) = (
            format!("a{n}"),
            format!("b{n}"),
            format!("c{n}"),
            format!("d{n}"),
        );
        let (names, assignable) = (self.names.len(), self.assignable.len());
        for name in [&a, &b, &c] {
            self.names.push(name.clone());
            self.assignable.push(name.clone());
        }
        self.function = Some(strict);
        let mut body = Vec::new();
        if strict {
            body.push("\"use strict\";".to_string());
        }
        body.push(format!("var {c} = cap({});", self.expr(3)));
        for _ in 0..1 + self.rng.below(3) {
            body.push(self.simple());
        }
        let closure = self.rng.below(3);
        match closure {
            0 => {
                self.names.push(d.clone());
                let (next, shown) = (self.expr(3), self.expr(2));
                self.names.pop();
                body.push(format!(
                    "return function ({d}) {{ {c} = cap({next}); return [{c}, {shown}]; }};"
                ));
            }
            1 => {
                // An arrow function has its function's `this` and `arguments`.
                self.names.push(d.clone());
                body.push(format!("return ({d}) => {};", self.expr(3)));
                self.names.pop();
            }
            _ => body.push(format!("return {};", self.expr(3))),
        }
        self.function = None;
        self.names.truncate(names);
        self.assignable.truncate(assignable);
        self.functions += 1;

        let declaration = format!(
            "function f{n}({a}, {b}) {{\n    {}\n}}",
            body.join("\n    ")
        );
        let (x, y, z) = (self.expr(2), self.expr(2), self.expr(2));
        let call = match closure {
            0 | 1 => format!("var g{n} = f{n}({x}, {y}); out(g{n}({z}), g{n}({x}));"),
            _ => format!(
                "out(f{n}({x}, {y}), f{n}.call({z}, {x}), new f{n}({y}), f{n}.length, f{n}.name);"
            ),
        };
        [declaration, guarded(&call)]
    }

    /// A value an iteration or a pattern takes: an array, a string, or any expression.
    fn iterable(&mut self) -> String {
        match self.rng.below(4) {
            0 if !self.arrays.is_empty() => self.rng.pick(&self.arrays).clone(),
            1 => format!(
                "\"{}\"",
                ["", "ab", "a\\uD83D\\uDE00b", "\\uDC00x"][self.rng.below(4)]
            ),
            2 => format!("[{}, , {}]", self.expr(2), self.expr(2)),
            _ => self.expr(2),
        }
    }

    /// A statement of the syntax ES2015 and later add: destructuring, spread, iteration,
    /// templates and computed keys.
    fn modern(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        let body = match self.rng.below(9) {
            0 => {
                let (value, default) = (self.iterable(), self.expr(2));
                format!("var [p{n}, , q{n} = {default}, ...r{n}] = {value}; out(p{n}, q{n}, r{n});")
            }
            1 => {
                let (value, default) = (self.expr(2), self.expr(2));
                let key = self.rng.pick(PROPERTIES);
                format!(
                    "var {{ {key}: p{n}, b: q{n} = {default}, ...r{n} }} = keyed({value}); out(p{n}, q{n}, r{n});"
                )
            }
            2 => format!(
                "out([{}, ...{}, {}]);",
                self.expr(2),
                self.iterable(),
                self.expr(1)
            ),
            3 => format!(
                "out({{ a: {}, ...keyed({}), b: 1 }});",
                self.expr(2),
                self.expr(2)
            ),
            4 => {
                let leave = ["", "break;", "continue;"][self.rng.below(3)];
                // Eight turns at most: a function the body calls may push to the array.
                format!(
                    "var w{n} = 0; for (const v{n} of {}) {{ if (++w{n} > 8) break; out(v{n}); if ({}) {{ {leave} }} }}",
                    self.iterable(),
                    self.expr(1)
                )
            }
            5 if self.assignable.len() > 1 => {
                let a = self.rng.pick(&self.assignable).clone();
                let b = self.rng.pick(&self.assignable).clone();
                format!("[{a}, {b}] = [{b}, {a}]; out({a}, {b});")
            }
            6 => format!(
                "out(((s, ...v) => [s, s.raw, v])`x${{{}}}y\\n${{{}}}`);",
                self.expr(2),
                self.expr(2)
            ),
            7 => format!(
                "out({{ [{}]: {}, [\"k\" + {}]: () => 0 }});",
                self.expr(1),
                self.expr(2),
                self.expr(1)
            ),
            _ => format!(
                "out(Math.max(...[{}, 2]), String(...{}));",
                self.expr(1),
                self.iterable()
            ),
        };
        guarded(&body)
    }

    /// A class with public, private and static fields, methods and accessors, and a class
    /// that extends it, used at once.
    fn class(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        let (a, b, c) = (self.expr(2), self.expr(2), self.expr(2));
        let base = format!(
            "class C{n} {{ #p = {a}; q = this.#p; static s = {b}; \
             constructor(x) {{ this.x = x; }} m(y) {{ return [this.#p, this.x, y]; }} \
             get g() {{ return this.#p; }} set g(v) {{ this.#p = v; }} \
             #h() {{ return this.q; }} h() {{ return this.#h(); }} \
             static has(o) {{ return #p in o; }} }}"
        );
        let derived = format!(
            "class D{n} extends C{n} {{ #r = 1; constructor(x) {{ super(x); this.#r = x; }} \
             m(y) {{ return [super.m(y), this.#r]; }} static {{ this.t = super.s; }} }}"
        );
        let uses = format!(
            "var d{n} = new D{n}({c}); out(d{n}.m({a}), d{n}.g, d{n}.h(), C{n}.has(d{n}), \
             C{n}.has({{}}), D{n}.t); d{n}.g = {b}; out(d{n}.g, Object.keys(d{n}));"
        );
        guarded(&format!("{base} {derived} {uses}"))
    }

    /// A generator with `yield`, `yield*` and a `finally`, stepped, spread and closed.
    fn generator(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        let (b, c, d, e) = (self.expr(2), self.expr(2), self.expr(2), self.expr(2));
        let body = format!(
            "function* G{n}(a) {{ var s = yield a; yield* [s, {b}]; \
             try {{ yield {c}; }} finally {{ out(\"f{n}\"); }} return a; }} \
             var i{n} = G{n}({d}); var r{n} = i{n}.next(); out(r{n}.value, r{n}.done); \
             r{n} = i{n}.next({e}); out(r{n}.value, r{n}.done); out([...G{n}({b})]); \
             r{n} = i{n}.return({c}); out(r{n}.value, r{n}.done); out(i{n}.next().done);"
        );
        guarded(&body)
    }

    /// An async function with `await`, a chain of promises and an async generator read by
    /// `for await`, whose output comes in the order the job queue runs them.
    fn asynchronous(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        let (b, c, d, e) = (self.expr(2), self.expr(2), self.expr(2), self.expr(2));
        let body = format!(
            "async function A{n}(a) {{ out(\"a{n}\", a); var s = await a; \
             try {{ await Promise.reject({b}); }} catch (x) {{ out(\"c{n}\", x, s); }} \
             return {c}; }} \
             async function* G{n}(a) {{ yield a; yield* [{b}, Promise.resolve({c})]; \
             try {{ yield await {d}; }} finally {{ out(\"f{n}\"); }} }} \
             A{n}({d}).then(v => out(\"t{n}\", v)); \
             Promise.resolve({e}).then(v => {{ out(\"p{n}\", v); throw {b}; }}) \
             .catch(x => out(\"r{n}\", x)).finally(() => out(\"z{n}\")); \
             (async () => {{ for await (var v of G{n}({e})) out(\"g{n}\", v); }})(); \
             Promise.all([{b}, A{n}({c})]).then(v => out(\"l{n}\", v)); out(\"s{n}\");"
        );
        guarded(&body)
    }

    /// Sloppy code's Annex B: functions declared in blocks and as an `if` clause, read
    /// before and after, `__proto__` in a literal, and legacy octal literals and escapes.
    fn annex_b(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        let (a, b, c) = (self.expr(2), self.expr(2), self.expr(2));
        let condition = self.boolean();
        let body = format!(
            "out(typeof B{n}); {{ out(typeof B{n}); function B{n}() {{ return {a}; }} }} \
             out(B{n}()); if ({condition}) function I{n}() {{ return {b}; }} out(typeof I{n}); \
             var P{n} = {{ __proto__: {{ p: {c} }}, q: 010 }}; out(P{n}.p, P{n}.q, \"\\101\\7\" === \"A\\x07\"); \
             {{ let L{n} = {a}; {{ function L{n}() {{}} }} out(L{n}); }}"
        );
        format!("try {{ {body} }} catch (e) {{ out(e); }}")
    }

    /// Sloppy code that names its scope at run time: a direct eval that declares in its
    /// function and reads the function's names, an indirect one, a `with` statement, the
    /// values of statements an eval gives, and a function made from text.
    fn dynamic(&mut self) -> String {
        let n = self.dynamic;
        self.dynamic += 1;
        let (a, b, c) = (self.expr(2), self.expr(2), self.edge());
        let key = self.rng.pick(PROPERTIES);
        let body = match self.rng.below(4) {
            0 => format!(
                "function E{n}(p) {{ var x{n} = {a}; eval(\"var y{n} = p; function g{n}() {{ return x{n}; }}\"); \
                 out(y{n}, g{n}(), delete y{n}, typeof y{n}, eval(\"typeof x{n}\")); return eval(\"arguments.length\"); }} \
                 out(E{n}({b}), typeof y{n}, (0, eval)(\"typeof x{n}\"));"
            ),
            1 => format!(
                "var W{n} = {{ {key}: {a}, u: 1 }}; W{n}[Symbol.unscopables] = {{ u: true }}; var u = {c}; \
                 with (W{n}) {{ out({key}, u); {key} = {c}; var u = 2; out(typeof {key}); }} out(W{n}.{key}, W{n}.u, u);"
            ),
            2 => format!(
                "var e{n} = {a}; out(eval(\"e{n}; if (e{n}) {{}}\"), eval(\"e{n};\"), eval(\"do {{ e{n}; break; }} while (false)\"), \
                 eval(\"try {{ e{n} }} finally {{ 3 }}\"), eval(e{n}));"
            ),
            _ => format!(
                "var F{n} = Function(\"a\", \"b\", \"return [a, b];\"); out(F{n}({a}, {b}), F{n}.name, F{n}.length, String(F{n}));"
            ),
        };
        guarded(&body)
    }

    /// Two modules that import each other, which the program runs after its script: a
    /// binding read before its module runs, a namespace, and at times a top-level `await`.
    fn modules(&mut self) -> String {
        let (a, b) = (self.rng.below(12), self.rng.below(12));
        let wait = if self.rng.chance(50) { "await 0; " } else { "" };
        format!(
            "{MODULE_MARK}main.js\nimport {{ v, f }} from \"./m.js\"; import * as ns from \"./m.js\"; \
             out(\"main\", v, f(), Object.keys(ns)); export let w = {a};\
             {MODULE_MARK}m.js\nimport {{ w }} from \"./main.js\"; export var v = {b}; out(\"m\"); {wait}\
             export function f() {{ try {{ return w; }} catch (e) {{ return e.constructor.name; }} }}"
        )
    }

    /// A declaration of a variable, an object or an array.
    fn declaration(&mut self) -> String {
        let n = self.next;
        self.next += 1;
        match self.rng.below(6) {
            0 | 1 => {
                let name = format!("v{n}");
                self.names.push(name.clone());
                self.assignable.push(name.clone());
                format!("var {name} = {};", self.edge())
            }
            2 => {
                let name = format!("l{n}");
                self.names.push(name.clone());
                self.assignable.push(name.clone());
                format!("let {name} = {};", self.edge())
            }
            3 => {
                // Assigned too: a constant refuses.
                let name = format!("k{n}");
                self.names.push(name.clone());
                self.assignable.push(name.clone());
                format!("const {name} = {};", self.edge())
            }
            4 => {
                let name = format!("o{n}");
                self.names.push(name.clone());
                self.objects.push(name.clone());
                let (a, b) = (self.edge(), self.edge());
                match self.rng.below(3) {
                    0 => format!("var {name} = {{}};"),
                    1 => format!("var {name} = {{ a: {a}, b: {b} }};"),
                    _ => format!("var {name} = {{ b: {a}, 1: {b}, a: 1, 0: 2 }};"),
                }
            }
            _ => {
                let name = format!("a{n}_");
                self.names.push(name.clone());
                self.arrays.push(name.clone());
                let (a, b) = (self.edge(), self.edge());
                match self.rng.below(3) {
                    0 => format!("var {name} = [];"),
                    1 => format!("var {name} = [flat({a}), flat({b})];"),
                    _ => format!("var {name} = [flat({a}), , flat({b}), 3];"),
                }
            }
        }
    }
}

/// The program of `seed`. Its table gives one operator, `seed` modulo their number, every
/// edge value as an operand, opposite a value the rest of `seed` chooses.
pub fn generate(seed: u64) -> Generated {
    let mut statements: Vec<String> = START.iter().map(|line| line.to_string()).collect();
    let mut reached = BTreeSet::new();
    let operator = (seed % OPERATORS.len() as u64) as usize;
    let shift = (seed / OPERATORS.len() as u64) as usize;
    let power = OPERATORS[operator].starts_with("**");
    let partners = if power { POWERS } else { EDGES };
    for (index, edge) in EDGES.iter().enumerate() {
        let other = (index + shift) % partners.len();
        statements.push(guarded(&format!(
            "out({});",
            apply(operator, edge, partners[other])
        )));
        reached.insert((operator, index, 0));
        if power {
            statements.push(guarded(&format!(
                "out({});",
                apply(operator, partners[other], edge)
            )));
            reached.insert((operator, index, 1));
        } else if operands(operator) == 2 {
            reached.insert((operator, other, 1));
        }
    }

    let mut g = Generator {
        rng: Rng::new(seed),
        names: Vec::new(),
        assignable: Vec::new(),
        objects: Vec::new(),
        arrays: Vec::new(),
        functions: 0,
        calls: true,
        function: None,
        next: 0,
        dynamic: 0,
    };
    let mut extra = Rng::new(!seed);
    for _ in 0..5 {
        statements.push(g.declaration());
    }
    for _ in 0..25 + g.rng.below(25) {
        match g.rng.below(100) {
            0..=45 => statements.push(g.simple()),
            46 | 47 => statements.push(g.collection()),
            48 | 49 => statements.push(g.proxy()),
            50 => statements.push(g.helpers()),
            51 => statements.push(g.weak()),
            52 | 53 => statements.push(g.annex_b()),
            54 | 55 => statements.push(g.asynchronous()),
            56 | 57 => statements.push(g.generator()),
            58 | 59 => statements.push(g.class()),
            60..=79 => statements.push(g.compound()),
            80..=88 if g.functions < 4 => statements.extend(g.function()),
            89..=92 => statements.push(g.modern()),
            93..=96 => statements.push(g.declaration()),
            // Seldom, what a statement throws ends the program.
            97 => statements.push(format!("out({});", g.expr(3))),
            98 if g.rng.chance(25) => statements.push(format!("throw {};", g.expr(2))),
            _ => statements.push(g.simple()),
        }
        // From a stream of its own, so that the statements of the first stay as they were.
        std::mem::swap(&mut g.rng, &mut extra);
        if g.rng.chance(4) {
            statements.push(g.dynamic());
        }
        std::mem::swap(&mut g.rng, &mut extra);
    }
    // After the others, so that the statements before are what the seed gave before.
    for _ in 0..g.rng.below(3) {
        statements.push(g.buffer());
    }
    for _ in 0..g.rng.below(4) {
        statements.push(g.typed());
    }
    statements.push(guarded(&format!("out({});", g.names.join(", "))));
    // Last, as what follows the first module's mark is modules.
    std::mem::swap(&mut g.rng, &mut extra);
    if g.rng.chance(20) {
        statements.push(g.modules());
    }
    Generated {
        statements,
        reached,
    }
}

/// `statements` without those the difference does not need: removes runs of statements,
/// then single ones, while `differs` says the rest still differs, until no statement can
/// go.
pub fn reduce(mut statements: Vec<String>, differs: &mut dyn FnMut(&str) -> bool) -> Vec<String> {
    let mut run = statements.len().div_ceil(2).max(1);
    loop {
        let (mut start, mut removed) = (0, false);
        while start < statements.len() {
            let end = (start + run).min(statements.len());
            let mut rest = statements.clone();
            rest.drain(start..end);
            if differs(&rest.join("\n")) {
                (statements, removed) = (rest, true);
            } else {
                start = end;
            }
        }
        match (run, removed) {
            (1, false) => return statements,
            (_, false) => run = run.div_ceil(2),
            _ => {}
        }
    }
}

/// A generated program the two engines differ on.
pub struct Found {
    /// The program's seed.
    pub seed: u64,
    /// How many statements the program has.
    pub statements: usize,
    /// The statements the difference needs.
    pub reduced: Vec<String>,
    /// What differs in what the reduced program does.
    pub difference: String,
}

impl fmt::Display for Found {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kept, of) = (self.reduced.len(), self.statements);
        writeln!(f, "{}", self.difference)?;
        writeln!(
            f,
            "seed {}, reduced to {kept} of {of} statements:",
            self.seed
        )?;
        write!(f, "{}", self.reduced.join("\n"))
    }
}

/// What both engines printed before official QuickJS met one of its limits, which are not
/// compared, and no end. `None` when it met none.
fn before_a_limit(luna: &Outcome, oracle: &Outcome) -> Option<(Outcome, Outcome)> {
    let kept = oracle.limit?;
    let cut = |outcome: &Outcome| Outcome {
        printed: outcome
            .printed
            .lines()
            .take(kept)
            .map(|line| format!("{line}\n"))
            .collect(),
        ended: Ended::Normal,
        limit: None,
        job_errors: 0,
    };
    Some((cut(luna), cut(oracle)))
}

/// Runs the program of `seed` on `luna-js` and on `oracle`, which is given the program
/// after the printer. `None` when both print the same and end the same way, else the
/// difference, with the program reduced.
pub fn check(seed: u64, oracle: &mut dyn FnMut(&str) -> Result<Outcome, String>) -> Option<Found> {
    let generated = generate(seed);
    let name = format!("seed {seed}");
    let mut differs = |source: &str| {
        let program = program(source);
        match (run(&program), oracle(&program)) {
            (Ok(luna), Ok(oracle)) => match before_a_limit(&luna, &oracle) {
                Some((luna, oracle)) => difference(&name, &luna, &oracle),
                None => difference(&name, &luna, &oracle),
            },
            // Neither ended: each met its limit.
            (Err(_), Err(_)) => None,
            (Err(failed), _) | (_, Err(failed)) => Some(format!("{name}: {failed}")),
        }
    };
    differs(&generated.source())?;
    let statements = generated.statements.len();
    let reduced = reduce(generated.statements, &mut |source| {
        differs(source).is_some()
    });
    let difference = differs(&reduced.join("\n")).expect("the reduced program differs");
    Some(Found {
        seed,
        statements,
        reduced,
        difference,
    })
}
