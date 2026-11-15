//! The bound on nesting. The parser and the compiler recurse once or more for each level of
//! brackets and for each prefix operator, so a source is refused before it is parsed when
//! it nests deeper than they are known to recurse safely.

use super::SyntaxError;

/// How deep brackets and template substitutions may nest, and how long a run of prefix
/// operators may be.
pub const MAX_NESTING: u32 = 256;

/// What the scan is inside of.
enum Inside {
    /// A bracket.
    Bracket,
    /// The text of a template literal.
    Template,
}

/// Fails at the first place where `text` nests deeper than [`MAX_NESTING`].
///
/// This reads `text` as a lexer would, without telling a regular expression from a
/// division by more than the token before it: a literal such as `/[(]/` is skipped whole,
/// and one the scan takes for a division only miscounts until its line ends.
pub(super) fn check(text: &str) -> Result<(), SyntaxError> {
    let bytes = text.as_bytes();
    let too_deep = |at: usize| SyntaxError::new("the source is nested too deeply", at as u32);
    let mut stack: Vec<Inside> = Vec::new();
    // How many of them are brackets.
    let mut depth = 0;
    // Whether the last token ends an expression: then a `/` divides.
    let mut after_value = false;
    let mut prefix_run = 0;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let next = bytes.get(at + 1).copied();
        if matches!(stack.last(), Some(Inside::Template)) {
            match (byte, next) {
                (b'\\', _) => at += 1,
                (b'`', _) => {
                    stack.pop();
                    after_value = true;
                }
                (b'$', Some(b'{')) => {
                    stack.push(Inside::Bracket);
                    depth += 1;
                    after_value = false;
                    at += 1;
                    if depth > MAX_NESTING {
                        return Err(too_deep(at));
                    }
                }
                _ => {}
            }
            at += 1;
            continue;
        }
        match (byte, next) {
            (b'/', Some(b'/')) => {
                at += bytes[at..]
                    .iter()
                    .position(|byte| *byte == b'\n')
                    .unwrap_or(bytes.len() - at);
                continue;
            }
            (b'/', Some(b'*')) => {
                let end = text[at + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| at + 2 + end + 2);
                at = end;
                continue;
            }
            (b'/', _) if !after_value => {
                // A regular expression: to its closing `/`, a class's brackets hiding one.
                let mut in_class = false;
                at += 1;
                while at < bytes.len() && bytes[at] != b'\n' {
                    match bytes[at] {
                        b'\\' => at += 1,
                        b'[' => in_class = true,
                        b']' => in_class = false,
                        b'/' if !in_class => break,
                        _ => {}
                    }
                    at += 1;
                }
                after_value = true;
            }
            (b'"' | b'\'', _) => {
                at += 1;
                while at < bytes.len() && bytes[at] != byte && bytes[at] != b'\n' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                after_value = true;
            }
            (b'`', _) => stack.push(Inside::Template),
            (b'(' | b'[' | b'{', _) => {
                stack.push(Inside::Bracket);
                depth += 1;
                after_value = false;
                if depth > MAX_NESTING {
                    return Err(too_deep(at));
                }
            }
            (b')' | b']' | b'}', _) => {
                // A closing bracket ends the innermost one; a stray one is the parser's to
                // report.
                if matches!(stack.last(), Some(Inside::Bracket)) {
                    stack.pop();
                    depth -= 1;
                }
                after_value = byte != b'}';
            }
            (b'!' | b'~' | b'+' | b'-', _) => {
                prefix_run += 1;
                if prefix_run > MAX_NESTING {
                    return Err(too_deep(at));
                }
                after_value = false;
                at += 1;
                continue;
            }
            (b' ' | b'\t' | b'\n' | b'\r', _) => {
                at += 1;
                continue;
            }
            _ if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80 => {
                let word = |byte: &u8| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | 0x80..)
                };
                let start = at;
                while at < bytes.len() && word(&bytes[at]) {
                    at += 1;
                }
                // After a keyword that takes an operand, a `/` starts a regular expression.
                let operand_follows = [
                    "return",
                    "typeof",
                    "instanceof",
                    "in",
                    "of",
                    "new",
                    "delete",
                    "void",
                    "throw",
                    "case",
                    "do",
                    "else",
                    "yield",
                    "await",
                ];
                after_value = !operand_follows.contains(&&text[start..at]);
                prefix_run = 0;
                continue;
            }
            _ => after_value = false,
        }
        prefix_run = 0;
        at += 1;
    }
    Ok(())
}
