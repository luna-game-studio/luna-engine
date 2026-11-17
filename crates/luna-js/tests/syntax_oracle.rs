//! The syntax oracle: test262's files in scope, and mutations of each (tokens dropped,
//! doubled and swapped by a seeded generator), parsed by `luna_js::syntax` and compiled
//! without running by official QuickJS; the two accept or refuse each input alike, leaving
//! out what is nested past the depth bound or past QuickJS's own stack. A bounded run here;
//! `SYNTAX_ORACLE_SECONDS` runs for that long instead, and `SYNTAX_ORACLE_DIFFERENCES` names
//! a file for every input that differs. Needs the cache
//! `tools/fetch-js-sources.sh` fills.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use luna_js::regexp::{Budget as RegExpBudget, Flags, Program};
use luna_js::syntax::ast::{
    Argument, ArrowFunctionExpression, AssignmentTarget, BinaryExpression, BinaryOperator,
    BindingIdentifier, BindingPattern, CallExpression, CatchClause, Class, Declaration,
    ExportDeclaration, Expression, PropertyDefinition, RegExpLiteral, SimpleAssignmentTarget,
    Statement,
};
use luna_js::syntax::visit::{Visit, walk};
use luna_js::syntax::{Arena, Context, Error, Goal, Source, Unbounded, parse};
use luna_js::testing::test262::{Run, metadata};
use luna_js_oracle::{Compiled, compile};

/// The first regular expression literal whose pattern the engine refuses, as written.
struct BadPattern(Option<String>);

impl<'a> Visit<'a> for BadPattern {
    fn visit_reg_exp_literal(&mut self, it: &'a RegExpLiteral<'a>) {
        let pattern: Vec<u16> = Source::from_wtf8(it.pattern)
            .unwrap()
            .to_utf16(0, it.pattern.len() as u32);
        let flags: Vec<u16> = it.flags.encode_utf16().collect();
        let mut budget = RegExpBudget {
            fuel: u64::MAX,
            memory: u64::MAX,
        };
        let refused = match Flags::parse(&flags) {
            Ok(flags) => !matches!(Program::compile(&pattern, flags, &mut budget), Ok(Ok(_))),
            Err(_) => true,
        };
        if refused && self.0.is_none() {
            let pattern = String::from_utf16_lossy(&pattern);
            self.0 = Some(format!("/{pattern}/{}", it.flags));
        }
    }
}

/// What luna makes of `text`: `Some(true)` when it compiles, `None` when it is nested past
/// the bound.
fn luna(text: &str, module: bool) -> Option<bool> {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let goal = if module { Goal::Module } else { Goal::Script };
    match parse(&arena, &source, goal, &Context::default(), &mut Unbounded) {
        Ok(parsed) => {
            let mut patterns = BadPattern(None);
            patterns.visit_program(&parsed.program);
            Some(patterns.0.is_none())
        }
        Err(Error::Syntax(error)) if error.message == "the source is nested too deeply" => None,
        Err(_) => Some(false),
    }
}

/// Why luna refuses `text`, with the text around where, or that it accepts it.
fn why(text: &str, module: bool) -> String {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let goal = if module { Goal::Module } else { Goal::Script };
    match parse(&arena, &source, goal, &Context::default(), &mut Unbounded) {
        Err(Error::Syntax(error)) => {
            let at = error.span.start as usize;
            let mut from = at.saturating_sub(60);
            while !text.is_char_boundary(from) {
                from -= 1;
            }
            let mut to = (at + 60).min(text.len());
            while !text.is_char_boundary(to) {
                to += 1;
            }
            format!("{} at {at}: {:?}", error.message, &text[from..to])
        }
        Ok(parsed) => {
            let mut patterns = BadPattern(None);
            patterns.visit_program(&parsed.program);
            match patterns.0 {
                Some(pattern) => format!("the engine refuses the regular expression {pattern}"),
                None => "it parses".to_string(),
            }
        }
        Err(Error::Exhausted(why)) => format!("{why:?}"),
    }
}

/// Whether QuickJS accepts `text` only because it reads an array literal's elements without
/// the commas between them once past a hole or the 32nd element (`[, 1 2]`), which ECMA-262
/// refuses: luna refuses it, and commas where luna stops, 16 at most, are all it lacks.
fn quickjs_reads_elements_without_commas(text: &str, module: bool, quickjs_accepts: bool) -> bool {
    if !quickjs_accepts {
        return false;
    }
    let goal = if module { Goal::Module } else { Goal::Script };
    let mut text = text.to_string();
    for _ in 0..16 {
        let source = Source::new(&text).unwrap();
        let arena = Arena::new();
        let Err(Error::Syntax(error)) =
            parse(&arena, &source, goal, &Context::default(), &mut Unbounded)
        else {
            return false;
        };
        let at = error.span.start as usize;
        text.insert(at, ',');
        if luna(&text, module) == Some(true) {
            return true;
        }
    }
    false
}

/// Whether `callee` is the name `eval`, in parentheses or not.
/// Whether QuickJS refuses an assignment to `call`, which sloppy code allows: a call of
/// `eval`, or of `async` with a spread argument.
fn quickjs_refuses_assigning_to(call: &CallExpression) -> bool {
    let spread = || {
        let mut arguments = call.arguments.iter();
        arguments.any(|argument| matches!(argument, Argument::SpreadElement(_)))
    };
    match call.callee.without_parentheses() {
        Expression::Identifier(name) => name.name == "eval" || (name.name == "async" && spread()),
        _ => false,
    }
}

/// What QuickJS refuses in a tree that ECMA-262 allows: a word strict code reserves after a
/// class, which QuickJS reads as the class's strict body reads it (`class A {} let = 1;`),
/// a field named `prototype` that is not static (`class C { prototype }`), a call of
/// `eval` assigned to (`eval(x) = 1`), which sloppy code allows as it allows `f() = 1`, an
/// arrow whose one parameter is named `async` (`async => 1`), a private name's `in` on the
/// left of another `in` (`#x in o in p`), and an escaped punctuator in a class of a `v`
/// pattern (`/[\&]/v`).
struct QuickJsRefuses<'t>(&'t str, bool);

impl<'a> Visit<'a> for QuickJsRefuses<'_> {
    fn visit_class(&mut self, it: &'a Class<'a>) {
        let mut after = &self.0[it.span.end as usize..];
        loop {
            after = after.trim_start();
            if let Some(rest) = after.strip_prefix("/*") {
                after = rest.split_once("*/").map_or("", |(_, rest)| rest);
            } else if let Some(rest) = after.strip_prefix("//") {
                after = rest.split_once('\n').map_or("", |(_, rest)| rest);
            } else {
                break;
            }
        }
        let end = after
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .unwrap_or(after.len());
        let words = [
            "implements",
            "interface",
            "let",
            "package",
            "private",
            "protected",
            "public",
            "static",
            "yield",
        ];
        self.1 |= words.contains(&&after[..end]);
        walk::walk_class(self, it);
    }

    fn visit_assignment_target(&mut self, it: &'a AssignmentTarget<'a>) {
        if let AssignmentTarget::CallExpression(call) = it {
            self.1 |= quickjs_refuses_assigning_to(call);
        }
        walk::walk_assignment_target(self, it);
    }

    fn visit_simple_assignment_target(&mut self, it: &'a SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::CallExpression(call) = it {
            self.1 |= quickjs_refuses_assigning_to(call);
        }
        walk::walk_simple_assignment_target(self, it);
    }

    fn visit_arrow_function_expression(&mut self, it: &'a ArrowFunctionExpression<'a>) {
        let one = it.params.items.len() == 1 && it.params.rest.is_none();
        let unparenthesized = self.0[it.span.start as usize..].starts_with("async");
        self.1 |= !it.r#async && one && unparenthesized;
        walk::walk_arrow_function_expression(self, it);
    }

    fn visit_binary_expression(&mut self, it: &'a BinaryExpression<'a>) {
        use BinaryOperator::*;
        let private_in = matches!(it.left, Expression::PrivateInExpression(_));
        let relational = [
            LessThan,
            LessEqualThan,
            GreaterThan,
            GreaterEqualThan,
            In,
            Instanceof,
        ];
        self.1 |= relational.contains(&it.operator) && private_in;
        walk::walk_binary_expression(self, it);
    }

    fn visit_reg_exp_literal(&mut self, it: &'a RegExpLiteral<'a>) {
        let punctuators = b"&!#%,:;<=>@`~";
        let escaped = it.pattern.windows(2);
        let mut escaped = escaped.filter(|pair| pair[0] == b'\\');
        self.1 |= it.flags.contains('v') && escaped.any(|pair| punctuators.contains(&pair[1]));
    }

    fn visit_property_definition(&mut self, it: &'a PropertyDefinition<'a>) {
        let name = it.key.static_name();
        self.1 |= !it.r#static && !it.computed && name.as_deref() == Some("prototype");
        walk::walk_property_definition(self, it);
    }
}

/// Whether QuickJS refuses `text` only for what [`QuickJsRefuses`] finds: luna accepts it,
/// and it has such a place.
fn quickjs_refuses_what_ecma_262_allows(text: &str, module: bool) -> bool {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let goal = if module { Goal::Module } else { Goal::Script };
    let Ok(parsed) = parse(&arena, &source, goal, &Context::default(), &mut Unbounded) else {
        return false;
    };
    let mut refuses = QuickJsRefuses(text, false);
    refuses.visit_program(&parsed.program);
    refuses.1
}

/// Whether QuickJS accepts `text` only because it reads a property escape with an empty
/// value (`\p{ASCII=}`) as one without a value (`\p{ASCII}`), which ECMA-262 refuses: luna
/// accepts `text` read that way.
fn quickjs_reads_an_empty_property_value_as_none(text: &str, module: bool) -> bool {
    let mut read = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['p', 'P']) {
        let (before, from) = rest.split_at(at + 1);
        read.push_str(before);
        rest = from;
        if before.ends_with("\\p") || before.ends_with("\\P") {
            let name = rest.strip_prefix('{').map_or(0, |name| {
                1 + name
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(name.len())
            });
            if name > 0 && rest[name..].starts_with("=}") {
                read.push_str(&rest[..name]);
                rest = &rest[name + 1..];
            }
        }
    }
    read.push_str(rest);
    read != text && luna(&read, module) == Some(true)
}

/// Whether QuickJS accepts `text` only because its regular expressions accept a pattern
/// ECMA-262 refuses: a group name twice in one alternative (`(?<x>a)(?<x>b)`), and in a `v`
/// pattern a syntax character in `\q{…}` (`[\q{{a}]`), which QuickJS reads as any class
/// atom, or strings in a negated class (`[^\q{ab}]`, `[^\p{RGI_Emoji}]`). luna's engine
/// refuses the first pattern it refuses for one of these.
fn quickjs_accepts_a_pattern_ecma_262_refuses(text: &str, module: bool) -> bool {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let goal = if module { Goal::Module } else { Goal::Script };
    let Ok(parsed) = parse(&arena, &source, goal, &Context::default(), &mut Unbounded) else {
        return false;
    };
    let mut patterns = BadPattern(None);
    patterns.visit_program(&parsed.program);
    let Some(written) = patterns.0 else {
        return false;
    };
    let (pattern, flags) = written[1..].rsplit_once('/').unwrap();
    let mut names: Vec<&str> = pattern.split("(?<").skip(1).collect();
    names.retain(|name| !name.starts_with(['=', '!']));
    let names: Vec<&str> = names
        .iter()
        .filter_map(|n| n.split_once('>'))
        .map(|n| n.0)
        .collect();
    let twice = (1..names.len()).any(|at| names[..at].contains(&names[at]));
    let strings = pattern.split("\\q{").skip(1).any(|inside| {
        let mut chars = inside.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' if chars.as_str().starts_with("u{") => {
                    chars.by_ref().find(|c| *c == '}');
                }
                '\\' => {
                    chars.next();
                }
                '}' => return false,
                '{' | '(' | ')' | '[' | ']' | '/' | '-' => return true,
                _ => {}
            }
        }
        false
    });
    let of_strings = ["\\q{", "Basic_Emoji", "Emoji_Keycap_Sequence", "RGI_Emoji"];
    let negated = pattern.contains("[^") && of_strings.iter().any(|it| pattern.contains(it));
    twice || (flags.contains('v') && (strings || negated))
}

/// Whether QuickJS accepts `text` only because it does not check private names in code
/// after a `return` (`return\n this.#x`), or because it reads a number or a string alone in
/// an object pattern (`({3, a} = o)`), which ECMA-262 refuses: luna refuses it at such a
/// place.
fn quickjs_skips_what_ecma_262_refuses(text: &str, module: bool) -> bool {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let goal = if module { Goal::Module } else { Goal::Script };
    let Err(Error::Syntax(error)) =
        parse(&arena, &source, goal, &Context::default(), &mut Unbounded)
    else {
        return false;
    };
    let at = error.span.start as usize;
    let before = text[..at].trim_end();
    if error.message.starts_with("undefined private field") {
        let statement = before.strip_suffix('.').unwrap_or(before).trim_end();
        let statement = statement
            .strip_suffix("this")
            .unwrap_or(statement)
            .trim_end();
        let statement = statement.strip_suffix(';').unwrap_or(statement).trim_end();
        return statement.ends_with("return");
    }
    let (start, end) = (at, error.span.end as usize);
    if error
        .message
        .starts_with("invalid redefinition of lexical identifier")
        && !module
    {
        // A function of a script's top level: QuickJS leaves its clash with a lexical
        // binding to the script's instantiation.
        let renamed = format!(
            "{}{}{}",
            &text[..start],
            "$".repeat(end - start),
            &text[end..]
        );
        let source = Source::new(&renamed).unwrap();
        let arena = Arena::new();
        let Ok(parsed) = parse(&arena, &source, goal, &Context::default(), &mut Unbounded) else {
            return false;
        };
        return parsed.program.body.iter().any(|statement| {
            let Statement::FunctionDeclaration(function) = statement else {
                return false;
            };
            function
                .id
                .as_ref()
                .is_some_and(|id| id.span.start as usize == start)
        });
    }
    if error
        .message
        .starts_with("invalid assignment left-hand side")
    {
        // An assignment to a call, in parentheses, as the target of another.
        let inner = text[start..end]
            .trim_start_matches('(')
            .trim_end_matches(')');
        let source = Source::new(inner).unwrap();
        let arena = Arena::new();
        let Ok(parsed) = parse(&arena, &source, goal, &Context::default(), &mut Unbounded) else {
            return false;
        };
        let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() else {
            return false;
        };
        let Expression::AssignmentExpression(assignment) = &statement.expression else {
            return false;
        };
        return matches!(assignment.left, AssignmentTarget::CallExpression(_));
    }
    let key = before.ends_with(|c: char| c.is_ascii_digit() || c == '\'' || c == '"');
    key && luna(&format!("{}: _{}", &text[..at], &text[at..]), module) == Some(true)
}

/// The catch clauses whose parameter is a pattern binding `name` and whose block holds
/// the offset `at`.
struct CatchPatternAround<'n> {
    name: &'n str,
    at: u32,
    found: bool,
}

impl<'a> Visit<'a> for CatchPatternAround<'_> {
    fn visit_catch_clause(&mut self, it: &'a CatchClause<'a>) {
        struct Names<'n>(&'n str, bool);
        impl<'a> Visit<'a> for Names<'_> {
            fn visit_binding_identifier(&mut self, it: &'a BindingIdentifier<'a>) {
                self.1 |= it.name == self.0;
            }
        }
        if let Some(param) = &it.param
            && !matches!(param.pattern, BindingPattern::BindingIdentifier(_))
            && it.body.span.start < self.at
            && self.at < it.body.span.end
        {
            let mut names = Names(self.name, false);
            names.visit_binding_pattern(&param.pattern);
            self.found |= names.1;
        }
        walk::walk_catch_clause(self, it);
    }
}

/// Whether QuickJS accepts `text` only because it lets a lexical declaration of a catch
/// block redeclare a name the catch's pattern binds (`catch ({ f }) { let f; }`), which
/// ECMA-262 refuses as it refuses `catch (f) { let f; }`: luna refuses it there, and
/// accepts it with that declaration renamed.
fn quickjs_lets_a_catch_block_redeclare_a_pattern_s_name(text: &str, module: bool) -> bool {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let goal = if module { Goal::Module } else { Goal::Script };
    let Err(Error::Syntax(error)) =
        parse(&arena, &source, goal, &Context::default(), &mut Unbounded)
    else {
        return false;
    };
    if !error
        .message
        .starts_with("invalid redefinition of lexical identifier")
    {
        return false;
    }
    let (start, end) = (error.span.start as usize, error.span.end as usize);
    let renamed = format!(
        "{}{}{}",
        &text[..start],
        "$".repeat(end - start),
        &text[end..]
    );
    let source = Source::new(&renamed).unwrap();
    let arena = Arena::new();
    let Ok(parsed) = parse(&arena, &source, goal, &Context::default(), &mut Unbounded) else {
        return false;
    };
    let mut around = CatchPatternAround {
        name: &text[start..end],
        at: error.span.start,
        found: false,
    };
    around.visit_program(&parsed.program);
    around.found
}

/// Where the exported variable declarations of a tree end.
struct ExportedVariablesEnd(Vec<usize>);

impl<'a> Visit<'a> for ExportedVariablesEnd {
    fn visit_export_declaration(&mut self, it: &'a ExportDeclaration<'a>) {
        if let Declaration::VariableDeclaration(declaration) = &it.declaration
            && let Some(last) = declaration.declarations.last()
        {
            self.0.push(last.span.end as usize);
        }
        walk::walk_export_declaration(self, it);
    }
}

/// Whether QuickJS accepts the module `text` only because it reads on after an exported
/// variable declaration without the semicolon or line break that ends it (`export var x =
/// 1 2;`), which ECMA-262 refuses: luna refuses it, and accepts it with semicolons, a few at
/// most, where it stops, each right after such a declaration.
fn quickjs_reads_on_after_an_exported_variable(text: &str, module: bool, accepts: bool) -> bool {
    if !module || !accepts {
        return false;
    }
    let (mut text, mut inserted) = (text.to_string(), Vec::new());
    for _ in 0..4 {
        let at = {
            let source = Source::new(&text).unwrap();
            let arena = Arena::new();
            let goal = Goal::Module;
            match parse(&arena, &source, goal, &Context::default(), &mut Unbounded) {
                Err(Error::Syntax(error)) => error.span.start as usize,
                Err(Error::Exhausted(_)) => return false,
                Ok(parsed) => {
                    let mut ends = ExportedVariablesEnd(Vec::new());
                    ends.visit_program(&parsed.program);
                    let after = |at: &usize| {
                        let after = |end: &usize| *end <= *at && text[*end..*at].trim().is_empty();
                        ends.0.iter().any(after)
                    };
                    return !inserted.is_empty() && inserted.iter().all(after);
                }
            }
        };
        for place in &mut inserted {
            *place += usize::from(*place >= at);
        }
        inserted.push(at);
        text.insert(at, ';');
    }
    false
}

/// What official QuickJS makes of `text`: `None` when it met its own limits.
fn quickjs(text: &str, module: bool) -> Option<bool> {
    match compile(text.as_bytes(), module).unwrap_or_else(|missing| panic!("{missing}")) {
        Compiled::Compiled => Some(true),
        Compiled::SyntaxError => Some(false),
        Compiled::Limit => None,
    }
}

/// The tokens of `text`, roughly: names, numbers, strings, white space and comments, and
/// each other character.
fn tokens(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let byte = bytes[at];
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80;
        if word(byte) {
            while at < bytes.len() && word(bytes[at]) {
                at += 1;
            }
        } else if byte.is_ascii_whitespace() {
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
        } else if byte == b'"' || byte == b'\'' {
            at += 1;
            while at < bytes.len() && bytes[at] != byte && bytes[at] != b'\n' {
                at += if bytes[at] == b'\\' { 2 } else { 1 };
            }
            at = (at + 1).min(bytes.len());
        } else {
            at += 1;
        }
        while !text.is_char_boundary(at) {
            at += 1;
        }
        tokens.push(&text[start..at]);
    }
    tokens
}

/// A seeded generator of numbers (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

/// `text` with one to three of its tokens dropped, doubled or swapped with the next.
fn mutate(text: &str, rng: &mut Rng) -> String {
    let mut tokens = tokens(text);
    if tokens.len() < 2 {
        return text.to_string();
    }
    for _ in 0..1 + rng.below(3) {
        let at = rng.below(tokens.len() - 1);
        match rng.below(3) {
            0 => {
                tokens.remove(at);
            }
            1 => tokens.insert(at, tokens[at]),
            _ => tokens.swap(at, at + 1),
        }
        if tokens.len() < 2 {
            break;
        }
    }
    tokens.concat()
}

/// The inputs of a file: its text in each mode it runs in, and whether it is a module.
fn inputs(text: &str) -> Vec<(String, bool)> {
    let metadata = metadata(text);
    let flag = |name: &str| metadata.flags.iter().any(|flag| flag == name);
    if flag("module") {
        return vec![(text.to_string(), true)];
    }
    let strict = format!("\"use strict\";\n{text}");
    match () {
        () if flag("raw") || flag("noStrict") => vec![(text.to_string(), false)],
        () if flag("onlyStrict") => vec![(strict, false)],
        () => vec![(text.to_string(), false), (strict, false)],
    }
}

/// Compares the two on each input, in threads of a stack both have room on; the inputs
/// where they differ.
fn differences(inputs: &[(String, bool)]) -> Vec<String> {
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, || {
                    while let Some((text, module)) =
                        inputs.get(next.fetch_add(1, Ordering::Relaxed))
                    {
                        if let (Some(ours), Some(theirs)) =
                            (luna(text, *module), quickjs(text, *module))
                            && ours != theirs
                            && !quickjs_reads_elements_without_commas(text, *module, theirs)
                            && !quickjs_reads_on_after_an_exported_variable(text, *module, theirs)
                            && !(ours && quickjs_refuses_what_ecma_262_allows(text, *module))
                            && !(theirs
                                && quickjs_reads_an_empty_property_value_as_none(text, *module))
                            && !(theirs
                                && quickjs_lets_a_catch_block_redeclare_a_pattern_s_name(
                                    text, *module,
                                ))
                            && !(theirs
                                && quickjs_accepts_a_pattern_ecma_262_refuses(text, *module))
                            && !(theirs && quickjs_skips_what_ecma_262_refuses(text, *module))
                        {
                            let verdict = |accepts| if accepts { "accepts" } else { "refuses" };
                            let what = format!(
                                "luna {}, QuickJS {}: {}\n{text}",
                                verdict(ours),
                                verdict(theirs),
                                why(text, *module)
                            );
                            found.lock().unwrap().push(what);
                        }
                    }
                })
                .unwrap();
        }
    });
    found.into_inner().unwrap()
}

#[test]
fn the_inputs_left_out_for_quickjs_s_own_readings_are_only_those() {
    let empty_value = quickjs_reads_an_empty_property_value_as_none;
    assert!(empty_value("/\\p{ASCII=}/u;", false));
    assert!(!empty_value("/\\p{ASCII=No}/u;", false));
    assert!(!empty_value("/\\p{Nope=}/u;", false));
    let refuses = |text| quickjs_refuses_what_ecma_262_allows(text, false);
    assert!(refuses("class A {} /* c */ let = 1;"));
    assert!(!refuses("class A {} letter = 1;"));
    assert!(refuses("class C { static ;'prototype' }"));
    assert!(!refuses("class C { prototype() {} }"));
    assert!(!refuses("class C { ['prototype'] }"));
    assert!(refuses("if (eval('1') =! 0) {}"));
    assert!(refuses("(eval)(x)++;"));
    assert!(!refuses("f(x) = 1;"));
    assert!(refuses("f(async => 1);"));
    assert!(!refuses("f(async x => 1, (async) => 1);"));
    assert!(refuses("class C { #f; m() { #f in f in this; } }"));
    assert!(refuses("class C { #f; m() { #f in {} < 0; } }"));
    assert!(refuses("(async (...x = []) = {});"));
    assert!(!refuses("async(x) = 1;"));
    assert!(!refuses("class C { #f; m() { (#f in f) in this; } }"));
    assert!(refuses("/[\\&d&_]/v;"));
    assert!(!refuses("/[\\-]/v; /\\&/;"));
    let commas = quickjs_reads_elements_without_commas;
    assert!(commas("[, 1 2, 3 4];", false, true));
    assert!(!commas("f(1 2);", false, false));
    let read_on = quickjs_reads_on_after_an_exported_variable;
    assert!(read_on(
        "export var x = 1 2; export let y = await z 3;",
        true,
        true
    ));
    assert!(!read_on("export var x = 1 2;", false, true));
    assert!(!read_on("var x = 1 2;", true, true));
    let pattern = |text| quickjs_accepts_a_pattern_ecma_262_refuses(text, false);
    assert!(pattern("/(?<x>a|)(?<x>b)/;"));
    assert!(pattern("/[\\q{{0|2}]/v;"));
    assert!(pattern("/[^\\q{0|ab}--\\d]/v;"));
    assert!(pattern(
        "/[^\\p{Emoji_Keycap_Sequence}--\\p{Emoji_Keycap_Sequence}]/v;"
    ));
    assert!(!pattern("/(?<x>a)|(?<x>b)/; /[\\q{\\u{61}|b}]/v;"));
    assert!(!pattern("/(?<x>a)(?<y>/;"));
    let skips = |text| quickjs_skips_what_ecma_262_refuses(text, false);
    assert!(skips("class C { #x; m() { return\n this.#y; } }"));
    assert!(!skips("class C { #x; m() { this.#y; } }"));
    assert!(skips("for ({3, a = 4} of []);"));
    assert!(skips("((async (x) = x)) = 1;"));
    assert!(!skips("((a = x)) = 1;"));
    assert!(skips("let f = 1; if (0) ; function f() {}"));
    assert!(!skips("let f = 1; { var f; }"));
    assert!(!skips("for ({a b} of []);"));
    let redeclare = quickjs_lets_a_catch_block_redeclare_a_pattern_s_name;
    assert!(redeclare("try {} catch ({ f }) { function f() {} }", false));
    assert!(redeclare("try {} catch ([a, f]) { let f; }", false));
    assert!(!redeclare("try {} catch (f) { let f; }", false));
    assert!(!redeclare("try {} catch ({ f }) {} let f; let f;", false));
}

#[test]
fn test262_files_and_their_mutations_are_accepted_by_both_or_refused_by_both() {
    let run = Run::at_the_pin().unwrap_or_else(|missing| panic!("{missing}"));
    let files: Vec<String> = run
        .scope()
        .unwrap()
        .into_iter()
        .filter(|path| !path.starts_with("test/intl402/"))
        .map(|path| std::fs::read_to_string(run.test262.join(path)).unwrap())
        .collect();
    let seconds = std::env::var("SYNTAX_ORACLE_SECONDS")
        .ok()
        .and_then(|text| text.parse().ok());
    let until = seconds.map(|seconds| Instant::now() + Duration::from_secs(seconds));
    let mut rng = Rng(0x5eed_1234_abcd_ef01);
    let (mut compared, mut rounds, mut found) = (0, 0, Vec::new());
    loop {
        // A bounded run: every 20th file and a mutation of it; a timed run: every file and
        // a new mutation of each, round after round.
        let step = if until.is_some() { 1 } else { 20 };
        let mut round = Vec::new();
        for text in files.iter().step_by(step) {
            for (input, module) in inputs(text) {
                if rounds == 0 {
                    round.push((input.clone(), module));
                }
                round.push((mutate(&input, &mut rng), module));
            }
        }
        compared += round.len();
        found.extend(differences(&round));
        rounds += 1;
        if until.is_none_or(|until| Instant::now() >= until) {
            break;
        }
    }
    if let Some(path) = std::env::var_os("SYNTAX_ORACLE_DIFFERENCES") {
        std::fs::write(path, found.join("\n---\n")).unwrap();
    }
    // Each difference's verdict and place, then the first few inputs whole.
    let verdicts: Vec<&str> = found
        .iter()
        .filter_map(|what| what.lines().next())
        .collect();
    assert!(
        found.is_empty(),
        "{} of {compared} inputs in {rounds} rounds differ:\n{}\n\nthe first:\n{}",
        found.len(),
        verdicts.join("\n"),
        found
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n---\n")
    );
    println!("{compared} inputs in {rounds} rounds, no difference");
}
