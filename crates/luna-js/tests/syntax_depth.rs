//! The one bound of the tree's depth: for each recursive production and each chain the
//! parser builds in a loop, a source nested exactly to the bound parses, one level deeper
//! fails at the level that went too deep, and 100,000 levels fail without overflowing the
//! stack. The deepest parse fits the stack the engine publishes, with room for its
//! re-entries.

use luna_js::limits::{MAX_REENTRIES, NATIVE_STACK};
use luna_js::syntax::{
    ASYNC_CALL_UNITS, Arena, Context, Error, Exhausted, FUNCTION_UNITS, Goal, MAX_DEPTH,
    OPTIONAL_UNITS, Source, Unbounded, parse,
};

/// A nest: what comes before it, what opens and closes each level, what is inside, what
/// comes after, the units a level takes and the units the text around takes.
struct Shape {
    head: &'static str,
    open: &'static str,
    inner: &'static str,
    close: &'static str,
    tail: &'static str,
    units: u32,
    base: u32,
}

impl Shape {
    /// The source nested `depth` levels; a `#` in `open` is the level's number.
    fn text(&self, depth: usize) -> String {
        let mut text = String::from(self.head);
        for level in 0..depth {
            text.push_str(&self.open.replace('#', &level.to_string()));
        }
        text.push_str(self.inner);
        for _ in 0..depth {
            text.push_str(self.close);
        }
        text.push_str(self.tail);
        text
    }

    /// Where the level `level` (from 0) starts.
    fn level_start(&self, level: usize) -> u32 {
        let opens: usize = (0..level)
            .map(|l| self.open.replace('#', &l.to_string()).len())
            .sum();
        (self.head.len() + opens) as u32
    }

    /// The deepest nest the bound lets through.
    fn bound(&self) -> usize {
        ((MAX_DEPTH - self.base) / self.units) as usize
    }
}

/// Parses on a thread of the stack the engine publishes for a compile.
fn parse_on_published_stack(text: String, goal: Goal) -> Result<(), (String, u32)> {
    std::thread::Builder::new()
        .stack_size(NATIVE_STACK)
        .spawn(move || {
            let source = Source::new(&text).unwrap();
            let arena = Arena::new();
            match parse(&arena, &source, goal, &Context::default(), &mut Unbounded) {
                Ok(_) => Ok(()),
                Err(Error::Syntax(error)) => Err((error.message, error.span.start)),
                Err(Error::Exhausted(why)) => Err((format!("{why:?}"), 0)),
            }
        })
        .unwrap()
        .join()
        .unwrap()
}

const TOO_DEEP: &str = "the source is nested too deeply";

fn at_the_bound_parses(shape: &Shape, goal: Goal) {
    let depth = shape.bound();
    assert!(depth >= 100, "a bound of {depth} levels");
    assert_eq!(
        parse_on_published_stack(shape.text(depth), goal),
        Ok(()),
        "{depth} deep"
    );
}

fn one_deeper_is_nested_too_deeply(shape: &Shape, goal: Goal) {
    let depth = shape.bound() + 1;
    let (message, at) = parse_on_published_stack(shape.text(depth), goal).unwrap_err();
    assert_eq!(message, TOO_DEEP);
    // At the level that went too deep: inside the last level's opening, or for a chain
    // its last link.
    let (from, to) = match shape.open.is_empty() {
        true => {
            let last = shape.head.len() + shape.inner.len() + (depth - 1) * shape.close.len();
            (last as u32, (last + shape.close.len()) as u32)
        }
        false => (
            shape.level_start(depth - 1),
            shape.level_start(depth) + shape.inner.len() as u32 + 1,
        ),
    };
    assert!((from..=to).contains(&at), "{at} in {from}..={to}");
}

fn deep_100000_is_refused_without_overflow(shape: &Shape, goal: Goal) {
    let refused = parse_on_published_stack(shape.text(100_000), goal);
    assert_eq!(
        refused.map_err(|(message, _)| message),
        Err(TOO_DEEP.to_string())
    );
}

macro_rules! depth_tests {
    ($($name:ident: $goal:expr, $shape:expr;)*) => {
        $(mod $name {
            use super::*;

            #[test]
            fn at_the_bound_parses() {
                super::at_the_bound_parses(&$shape, $goal);
            }

            #[test]
            fn one_deeper_is_nested_too_deeply() {
                super::one_deeper_is_nested_too_deeply(&$shape, $goal);
            }

            #[test]
            fn deep_100000_is_refused_without_overflow() {
                super::deep_100000_is_refused_without_overflow(&$shape, $goal);
            }
        })*

        /// Every shape, for the measurement of the stack.
        fn every_shape() -> Vec<(&'static str, Shape, Goal)> {
            vec![$((stringify!($name), $shape, $goal)),*]
        }
    };
}

const fn shape(
    head: &'static str,
    open: &'static str,
    inner: &'static str,
    close: &'static str,
    units: u32,
    base: u32,
) -> Shape {
    Shape {
        head,
        open,
        inner,
        close,
        tail: "",
        units,
        base,
    }
}

const fn with_tail(shape: Shape, tail: &'static str) -> Shape {
    Shape { tail, ..shape }
}

const F: u32 = FUNCTION_UNITS;
const SCRIPT: Goal = Goal::Script;

depth_tests! {
    parenthesized_expressions: SCRIPT, shape("", "(", "1", ")", 1, 0);
    argument_lists: SCRIPT, shape("", "f(", "1", ")", 1, 0);
    array_literals: SCRIPT, shape("", "[", "1", "]", 1, 0);
    object_literals: SCRIPT, shape("x = ", "{a:", "1", "}", 1, 1);
    template_substitutions: SCRIPT, shape("", "`${", "1", "}`", 1, 0);
    logical_nots: SCRIPT, shape("", "!", "1", "", 1, 0);
    bitwise_nots: SCRIPT, shape("", "~", "1", "", 1, 0);
    unary_pluses: SCRIPT, shape("", "+ ", "1", "", 1, 0);
    negations: SCRIPT, shape("", "- ", "1", "", 1, 0);
    typeofs: SCRIPT, shape("", "typeof ", "1", "", 1, 0);
    voids: SCRIPT, shape("", "void ", "1", "", 1, 0);
    deletes: SCRIPT, shape("", "delete ", "1", "", 1, 0);
    awaits: SCRIPT, shape("async function f() { ", "await ", "1 }", "", 1, F);
    prefix_increments: SCRIPT, shape("", "++a[", "0", "]", 2, 0);
    sums: SCRIPT, shape("", "", "1", "+1", 1, 0);
    products: SCRIPT, shape("", "", "1", "*1", 1, 0);
    logical_ands: SCRIPT, shape("", "", "a", "&&a", 1, 0);
    logical_ors: SCRIPT, shape("", "", "a", "||a", 1, 0);
    coalesces: SCRIPT, shape("", "", "a", "??a", 1, 0);
    comparisons: SCRIPT, shape("", "", "a", "<a", 1, 0);
    shifts: SCRIPT, shape("", "", "a", "<<a", 1, 0);
    bitwise_ors: SCRIPT, shape("", "", "a", "|a", 1, 0);
    equalities: SCRIPT, shape("", "", "a", "==a", 1, 0);
    exponents: SCRIPT, shape("", "a ** ", "1", "", 1, 0);
    conditionals: SCRIPT, shape("", "a ? b : ", "1", "", 1, 0);
    conditional_consequents: SCRIPT, shape("", "a ? ", "1", " : b", 1, 0);
    assignments: SCRIPT, shape("var a; ", "a = ", "1", "", 1, 0);
    compound_assignments: SCRIPT, shape("var a; ", "a += ", "1", "", 1, 0);
    arrows: SCRIPT, shape("", "a => ", "1", "", F, 0);
    parenthesized_arrows: SCRIPT, shape("", "(a) => ", "1", "", F, 0);
    async_arrows: SCRIPT, shape("", "async a => ", "1", "", F, 0);
    arrow_bodies: SCRIPT, shape("", "() => {", "", "}", F, 0);
    yields: SCRIPT, shape("function* g() { ", "yield ", "1 }", "", 1, F);
    spreads: SCRIPT, shape("", "[...", "a", "]", 2, 0);
    news: SCRIPT, shape("", "new ", "A", "", 1, 0);
    member_chains: SCRIPT, shape("", "", "a", ".b", 1, 0);
    computed_member_chains: SCRIPT, shape("", "", "a", "[0]", 1, 0);
    call_chains: SCRIPT, shape("", "", "f", "()", 1, 0);
    tagged_template_chains: SCRIPT, shape("", "", "f", "``", 1, 0);
    optional_chains: SCRIPT, shape("", "", "a", "?.b", OPTIONAL_UNITS, 0);
    async_calls: SCRIPT, shape("", "async(", "1", ")", ASYNC_CALL_UNITS, 0);
    function_bodies: SCRIPT, shape("", "function f() {", "", "}", F, 0);
    method_bodies: SCRIPT, shape("", "class C# { m() {", "", "} }", 2 * F, 0);
    class_fields: SCRIPT, shape("", "class C# { x = () => {", "", "} }", 3 * F, 0);
    static_blocks: SCRIPT, shape("", "class C# { static {", "", "} }", 2 * F, 0);
    class_heritages: SCRIPT, shape("var C = ", "class extends ", "Object", " {}", F + 1, 1);
    computed_keys: SCRIPT, shape("x = ", "{[", "1", "]: 1}", 2, 1);
    array_patterns: SCRIPT, with_tail(shape("var ", "[", "a", "]", 1, 0), " = []");
    object_patterns: SCRIPT, with_tail(shape("var ", "{a:", "b", "}", 1, 0), " = {}");
    pattern_defaults: SCRIPT, with_tail(shape("var ", "[a = ", "1", "]", 2, 0), " = []");
    assignment_patterns: SCRIPT, with_tail(shape("", "[", "a", "]", 1, 0), " = []");
    blocks: SCRIPT, shape("", "{", "1;", "}", 1, 0);
    ifs: SCRIPT, shape("", "if (1) ", "1;", "", 1, 0);
    else_ifs: SCRIPT, shape("if (0) 0;", "", "", " else if (0) 0;", 1, 1);
    whiles: SCRIPT, shape("", "while (0) ", "1;", "", 1, 0);
    do_whiles: SCRIPT, shape("", "do ", "1;", " while (0);", 1, 0);
    fors: SCRIPT, shape("", "for (;;) ", "1;", "", 1, 0);
    for_ins: SCRIPT, shape("", "for (x in a) ", "1;", "", 1, 0);
    for_ofs: SCRIPT, shape("", "for (x of a) ", "1;", "", 1, 0);
    labels: SCRIPT, shape("", "l#: ", "1;", "", 1, 0);
    withs: SCRIPT, shape("", "with (a) ", "1;", "", 1, 0);
    tries: SCRIPT, shape("", "try {", "1;", "} finally {}", 1, 0);
    switches: SCRIPT, shape("", "switch (a) { case 1: ", "", "}", 1, 0);
    regular_expression_groups: SCRIPT, with_tail(shape("/", "(", "a", ")", 1, 1), "/");
    regular_expression_classes: SCRIPT, with_tail(shape("/", "[", "a", "]", 2, 1), "/v");
}

#[test]
fn the_deepest_parse_fits_the_native_stack() {
    // What the stack must keep for the engine's re-entries, at most 2 KiB each.
    let stack = NATIVE_STACK - MAX_REENTRIES as usize * 2048;
    let mut deepest = (0, "");
    for (name, shape, goal) in every_shape() {
        let text = shape.text(shape.bound());
        let used = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || {
                let source = Source::new(&text).unwrap();
                let arena = Arena::new();
                let parsed = parse(&arena, &source, goal, &Context::default(), &mut Unbounded);
                parsed
                    .map(|parsed| parsed.stack_used)
                    .map_err(|error| format!("{error:?}"))
            })
            .unwrap()
            .join()
            .unwrap()
            .unwrap();
        if used > deepest.0 {
            deepest = (used, name);
        }
    }
    println!(
        "the deepest parse, {}, takes {} bytes of stack: {} a unit of depth ({} built)",
        deepest.1,
        deepest.0,
        deepest.0 / MAX_DEPTH as usize,
        if cfg!(debug_assertions) {
            "dev"
        } else {
            "release"
        },
    );
    assert!(deepest.0 < stack, "{} bytes of {stack}", deepest.0);
}

#[test]
fn a_parse_past_a_lower_bound_its_context_sets_ends_out_of_stack() {
    let context = |max_depth| Context {
        max_depth: Some(max_depth),
        ..Context::default()
    };
    let parse_with = |text: &str, context: &Context| {
        let source = Source::new(text).unwrap();
        let arena = Arena::new();
        parse(&arena, &source, Goal::Script, context, &mut Unbounded).map(|_| ())
    };
    let nested = |depth: usize| format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
    // Parentheses take a unit each.
    assert_eq!(parse_with(&nested(100), &context(100)), Ok(()));
    assert_eq!(
        parse_with(&nested(101), &context(100)),
        Err(Error::Exhausted(Exhausted::Stack))
    );
    // Past the tree's own bound, the source is nested too deeply, whatever the context.
    let too_deep = parse_with(&nested(1100), &context(2000));
    assert!(matches!(too_deep, Err(Error::Syntax(_))), "{too_deep:?}");
}
