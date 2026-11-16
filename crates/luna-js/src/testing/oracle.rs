//! Comparing `luna-js` with an oracle, another engine that ran the same program: what
//! each printed and how each ended. Values are printed by [`PRINTER`], JavaScript both
//! engines run, so how a host prints is not compared; messages and `stack` never are.

use std::fmt::Write;

use super::{Host, Printed};
use crate::atom::Atom;
use crate::front::Goal;
use crate::heap::{Ref, Value};
use crate::object::{Call, Completion, JsObject};
use crate::runtime::Runtime;
use crate::string::JsString;

/// The fuel a program may use before it counts as one that does not end.
const FUEL: u64 = 200_000_000;

/// The printer: `show(value)` is a value as text, and `out(...values)` prints the values
/// shown, a space between them. An error shows as its `name`, never its message; an
/// object shows its enumerable properties three levels deep, an array its first eight
/// elements.
pub const PRINTER: &str = r#"function show(value, depth) {
    if (value === null) return "null";
    var type = typeof value;
    if (type === "string") return '"' + value + '"';
    if (type === "number") return value === 0 && 1 / value < 0 ? "-0" : "" + value;
    if (type === "symbol") return "Symbol(" + show(value.description) + ")";
    if (type === "function") return "function " + show(value.name);
    if (type !== "object") return "" + value;
    depth = depth | 0;
    if (depth > 2) return "...";
    var tag = Object.prototype.toString.call(value), parts = [], i;
    if (tag === "[object Error]") return "Error(" + show(value.name) + ")";
    if (tag === "[object Array]") {
        for (i = 0; i < value.length && i < 8; i++)
            parts.push(i in value ? show(value[i], depth + 1) : "hole");
        if (i < value.length) parts.push("of " + value.length);
        return "[" + parts.join(", ") + "]";
    }
    var keys = Object.keys(value);
    for (i = 0; i < keys.length; i++)
        parts.push(keys[i] + ": " + show(value[keys[i]], depth + 1));
    return (tag === "[object Object]" ? "" : tag) + "{" + parts.join(", ") + "}";
}
function out() {
    var line = [], i;
    for (i = 0; i < arguments.length; i++) line.push(show(arguments[i]));
    print(line.join(" "));
}
"#;

/// How a program ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// It ran to its end.
    Normal,
    /// It threw what nothing caught.
    Threw {
        /// The name of the constructor of what was thrown: `constructor.name` read from
        /// an object, and empty when that is not a string or a primitive was thrown.
        constructor: String,
    },
    /// It is not a program: no part of it ran.
    SyntaxError,
}

/// What a program did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// What `print` wrote: a line per call, the arguments as strings with a space between
    /// them. Printable ASCII is written as itself; every other UTF-16 code unit, and the
    /// backslash, as `\uXXXX`.
    pub printed: String,
    /// How it ended.
    pub ended: Ended,
    /// When the oracle met one of its limits (its memory, its stack, the length of a
    /// string), caught or not: how many lines it had printed before the first. What it
    /// printed after, and how it ended, are not compared. Never set for `luna-js`.
    pub limit: Option<usize>,
    /// How many of the jobs after the program threw: a cleanup callback's exception
    /// reaches the host, and the queue goes on.
    pub job_errors: usize,
}

/// The program both engines run for `source`: the printer, then `source`.
pub fn program(source: &str) -> String {
    format!("{PRINTER}{source}")
}

/// Appends `string` to `line` as [`Outcome::printed`] writes it.
fn escape(line: &mut String, string: &JsString) {
    for unit in string.units() {
        match unit {
            0x20..=0x7e if unit != u16::from(b'\\') => line.push(char::from(unit as u8)),
            _ => write!(line, "\\u{unit:04x}").expect("a string takes what is written"),
        }
    }
}

/// `print(...values)`: a line of the values as strings, a space between them.
fn gc(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    call.rt.clear_kept();
    call.rt.collect();
    Ok(Value::UNDEFINED)
}

fn print(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let mut line = String::new();
    for (index, value) in args.iter().enumerate() {
        if index > 0 {
            line.push(' ');
        }
        escape(&mut line, &call.rt.to_string(value)?);
    }
    line.push('\n');
    let printed: Ref<Printed> = call.data.to_ref().expect("print's data is its output");
    printed.0.borrow_mut().push_str(&line);
    Ok(Value::UNDEFINED)
}

/// The name of the constructor of `thrown`, when it is an object that has one that is a
/// string.
fn constructor_of(rt: &mut Runtime, thrown: &Value) -> String {
    let mut name = String::new();
    if thrown.to_ref::<JsObject>().is_none() {
        return name;
    }
    let constructor = rt.get_v(thrown, Atom::CONSTRUCTOR);
    let named = constructor.and_then(|constructor| rt.get_v(&constructor, Atom::NAME));
    if let Some(named) = named.ok().and_then(|named| JsString::from_value(&named)) {
        escape(&mut name, &named);
    }
    name
}

/// The line that starts each module of a program of modules: `//# module <name>`, after a
/// line break. What comes before the first runs as a script, then the first module, which
/// imports the others as `./<name>`.
pub const MODULE_MARK: &str = "\n//# module ";

/// A program's modules, each called by the name its mark gives.
struct Sections(Vec<(String, String)>);

impl Sections {
    fn of(source: &str) -> Sections {
        let parts = source.split(MODULE_MARK).skip(1);
        let named = parts.map(|part| {
            let (name, text) = part.split_once('\n').unwrap_or((part, ""));
            (name.to_string(), format!("\n{text}"))
        });
        Sections(named.collect())
    }
}

impl crate::embed::Host for Sections {
    fn load_module(
        &mut self,
        _: &str,
        specifier: &str,
        _: &[(String, String)],
    ) -> Result<crate::embed::ModuleSource, String> {
        let name = specifier.trim_start_matches("./");
        match self.0.iter().find(|(named, _)| named == name) {
            Some((name, text)) => Ok(crate::embed::ModuleSource {
                name: name.clone(),
                text: text.clone(),
            }),
            None => Err(format!("no module called '{name}'")),
        }
    }
}

/// Runs `source` as a script of a new realm of `luna-js` whose global object has `print`
/// and `gc`, which lets go what `WeakRef`s kept and runs the cycle pass: what official
/// QuickJS, which keeps nothing, frees at its `gc`; and then its modules, when it has
/// some ([`MODULE_MARK`]). Fails when the program did not end.
pub fn run(source: &str) -> Result<Outcome, String> {
    let mut host = Host::printing(print, Default::default());
    let function = host.rt.native_function("gc", 0, gc, Value::UNDEFINED);
    let (global, key) = (host.rt.global(), host.rt.name("gc"));
    let hidden = crate::object::Flags::WRITABLE.with(crate::object::Flags::CONFIGURABLE);
    host.rt.define(&global, &key, function.into(), hidden);
    host.rt.forgive();
    let name = "program.js";
    let sections = Sections::of(source);
    let source = match source.find(MODULE_MARK) {
        Some(first) => &source[..first],
        None => source,
    };
    if host.rt.compile(name, source, Goal::Script).is_err() {
        let (printed, ended) = (String::new(), Ended::SyntaxError);
        return Ok(Outcome {
            printed,
            ended,
            limit: None,
            job_errors: 0,
        });
    }
    host.rt.refuel(FUEL);
    let mut completion = host.rt.eval(name, source);
    // Then the first module, whose evaluation the jobs settle.
    let mut evaluated = None;
    if let (Ok(_), Some((entry, text))) = (&completion, sections.0.first().cloned()) {
        host.rt.set_host(Box::new(sections));
        completion = host.rt.run_module(&entry, &text);
        evaluated = completion.as_ref().ok().cloned();
    }
    let never = "the program did not end on luna-js";
    if completion
        .as_ref()
        .is_err_and(|thrown| thrown.terminated.is_some())
    {
        Err(never)?;
    }
    // Then the jobs, and those they queue: what a job throws (a cleanup callback's
    // exception) is not the program's end, but counted, as on the oracle.
    let mut job_errors = 0;
    loop {
        match host.rt.run_jobs() {
            Ok(()) => break,
            Err(thrown) if thrown.terminated.is_some() => Err(never)?,
            Err(_) => job_errors += 1,
        }
    }
    let rejected = evaluated.and_then(|promise| match host.rt.promise_state(&promise) {
        Some((crate::PromiseState::Rejected, reason)) => Some(reason),
        _ => None,
    });
    let completion = match rejected {
        Some(reason) => Err(crate::Exception::new(reason)),
        None => completion,
    };
    let ended = match completion {
        Ok(_) => Ended::Normal,
        Err(thrown) => Ended::Threw {
            constructor: constructor_of(&mut host.rt, &thrown.value),
        },
    };
    let printed = host.take_output();
    Ok(Outcome {
        printed,
        ended,
        limit: None,
        job_errors,
    })
}

/// The line split into the numbers written in it and the text between them.
fn numbers_in(line: &str) -> (Vec<&str>, Vec<&str>) {
    let (mut numbers, mut text, mut rest) = (Vec::new(), Vec::new(), line);
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let bytes = rest.as_bytes();
        let mut end = start;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
            end += 1;
        }
        if end < bytes.len() && bytes[end] == b'e' {
            let mut exponent = end + 1;
            if exponent < bytes.len() && matches!(bytes[exponent], b'+' | b'-') {
                exponent += 1;
            }
            if exponent < bytes.len() && bytes[exponent].is_ascii_digit() {
                end = exponent;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
            }
        }
        text.push(&rest[..start]);
        numbers.push(&rest[start..end]);
        rest = &rest[end..];
    }
    text.push(rest);
    (numbers, text)
}

/// Whether two lines differ only where `ours` writes a Number in fewer digits that read
/// back as the same Number: a power of two such as `2 ** -24`, where `luna-js` writes the
/// fewest digits ECMA-262 asks for and official QuickJS 17. Each such number is how
/// `luna-js` writes it, and QuickJS's is the same Number rounded to nearest at 17 digits,
/// in ECMA-262's layout.
pub fn fewer_digits_only(ours: &str, theirs: &str) -> bool {
    let ((our_numbers, our_text), (their_numbers, their_text)) =
        (numbers_in(ours), numbers_in(theirs));
    our_text == their_text
        && our_numbers.len() == their_numbers.len()
        && our_numbers
            .iter()
            .zip(&their_numbers)
            .all(|(a, b)| a == b || longer_form(a, b))
}

/// Whether `theirs` is the form QuickJS writes with 17 digits of the Number `ours` is
/// `luna-js`'s text of.
fn longer_form(ours: &str, theirs: &str) -> bool {
    let Ok(x) = ours.parse::<f64>() else {
        return false;
    };
    let digits = theirs
        .bytes()
        .take_while(|c| *c != b'e')
        .filter(u8::is_ascii_digit);
    let count = digits.skip_while(|c| *c == b'0').count();
    if luna_js_num::number_to_string(x) != ours || count != 17 {
        return false;
    }
    // `x` rounded to nearest at `count` significant digits.
    let rounded = format!("{:.*e}", count - 1, x);
    let (mantissa, exponent) = rounded.split_once('e').expect("an exponent");
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: i32 = exponent.parse().expect("an exponent");
    !digits.ends_with('0') && laid_out(&digits, exponent + 1) == theirs && theirs != ours
}

/// The digits `digits`, the value 0.`digits` × 10^`n`, in Number::toString's layout.
fn laid_out(digits: &str, n: i32) -> String {
    let k = digits.len() as i32;
    match n {
        _ if k <= n && n <= 21 => format!("{digits}{}", "0".repeat((n - k) as usize)),
        1..=21 => format!("{}.{}", &digits[..n as usize], &digits[n as usize..]),
        -5..=0 => format!("0.{}{digits}", "0".repeat(-n as usize)),
        _ => {
            let (first, rest) = digits.split_at(1);
            let point = if rest.is_empty() { "" } else { "." };
            let sign = if n - 1 < 0 { '-' } else { '+' };
            format!("{first}{point}{rest}e{sign}{}", (n - 1).abs())
        }
    }
}

/// What differs between what the program called `name` did on `luna-js` and on the
/// oracle: the first printed line that differs, else how the two ended. `None` when
/// nothing differs.
pub fn difference(name: &str, luna: &Outcome, oracle: &Outcome) -> Option<String> {
    let (ours, theirs) = (luna.printed.lines(), oracle.printed.lines());
    let (mut ours, mut theirs) = (ours.fuse(), theirs.fuse());
    for line in 1.. {
        let absent = "nothing";
        match (ours.next(), theirs.next()) {
            (None, None) => break,
            (ours, theirs) if ours == theirs => {}
            (Some(ours), Some(theirs)) if fewer_digits_only(ours, theirs) => {}
            (ours, theirs) => {
                let (ours, theirs) = (ours.unwrap_or(absent), theirs.unwrap_or(absent));
                return Some(format!(
                    "{name}: printed line {line} differs\n  luna-js: {ours}\n  oracle:  {theirs}"
                ));
            }
        }
    }
    if luna.ended != oracle.ended {
        let (ours, theirs) = (&luna.ended, &oracle.ended);
        return Some(format!(
            "{name}: the program ended differently\n  luna-js: {ours:?}\n  oracle:  {theirs:?}"
        ));
    }
    (luna.job_errors != oracle.job_errors).then(|| {
        let (ours, theirs) = (luna.job_errors, oracle.job_errors);
        format!(
            "{name}: jobs threw differently\n  luna-js: {ours} threw\n  oracle:  {theirs} threw"
        )
    })
}
