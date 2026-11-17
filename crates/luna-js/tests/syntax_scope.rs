//! The analysis: the scopes and symbols of ECMA-262's environments, what each reference
//! resolves to, the symbols closures capture, and the scopes a direct `eval` or a `with`
//! makes dynamic.

use luna_js::syntax::scope::{ScopeFlags, ScopeId, SymbolFlags, SymbolId};
use luna_js::syntax::{
    Analysis, Arena, Budget, Context, Exhausted, Goal, Source, Unbounded, parse,
};

/// The analysis of `text` as a script, given to `check`.
fn analyze(text: &str, check: impl FnOnce(&Analysis)) {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let parsed = parse(
        &arena,
        &source,
        Goal::Script,
        &Context::default(),
        &mut Unbounded,
    )
    .unwrap_or_else(|error| panic!("{text}: {error:?}"));
    check(&parsed.analysis);
}

/// The symbols named `name`, in the order they were made.
fn symbols(analysis: &Analysis, name: &str) -> Vec<SymbolId> {
    (0..analysis.symbols_len())
        .map(SymbolId::new)
        .filter(|symbol| analysis.symbol_name(*symbol) == name)
        .collect()
}

/// What each reference to `name` resolves to, in source order.
fn resolved(analysis: &Analysis, name: &str) -> Vec<Option<SymbolId>> {
    let mut references: Vec<_> = analysis
        .references()
        .filter(|(_, reference)| reference.name == name && !reference.removed)
        .map(|(_, reference)| (reference.span.start, reference.symbol_id()))
        .collect();
    references.sort_by_key(|(start, _)| *start);
    references.into_iter().map(|(_, symbol)| symbol).collect()
}

#[test]
fn a_body_var_named_as_a_parameter_is_its_own_symbol_when_the_parameters_are_not_plain() {
    analyze(
        "function f(a = 1, g = () => a) { var a; return a; }",
        |analysis| {
            let [parameter, body] = symbols(analysis, "a")[..] else {
                panic!("two symbols named a");
            };
            assert!(
                analysis
                    .symbol_flags(parameter)
                    .contains(SymbolFlags::Parameter)
            );
            let flags = analysis.symbol_flags(body);
            assert!(flags.is_var() && flags.contains(SymbolFlags::StartsWithParameter));
            assert_ne!(
                analysis.symbol_scope_id(parameter),
                analysis.symbol_scope_id(body)
            );
            // The parameters' closure sees the parameter; the body its own `var`.
            assert_eq!(resolved(analysis, "a"), [Some(parameter), Some(body)]);
        },
    );
}

#[test]
fn a_body_var_named_as_a_plain_parameter_is_the_parameter() {
    analyze("function f(a) { var a; return a; }", |analysis| {
        let [parameter] = symbols(analysis, "a")[..] else {
            panic!("one symbol named a");
        };
        let flags = analysis.symbol_flags(parameter);
        assert!(
            flags.contains(SymbolFlags::Parameter)
                && !flags.contains(SymbolFlags::StartsWithParameter)
        );
        assert_eq!(resolved(analysis, "a"), [Some(parameter)]);
    });
}

#[test]
fn a_class_declaration_has_an_inner_binding_apart_from_the_outer() {
    analyze("class C { m() { return C; } } C;", |analysis| {
        let [outer, inner] = symbols(analysis, "C")[..] else {
            panic!("two symbols named C");
        };
        assert!(analysis.symbol_flags(outer).contains(SymbolFlags::Class));
        assert_eq!(analysis.symbol_scope_id(outer), analysis.root_scope_id());
        let flags = analysis.symbol_flags(inner);
        assert!(flags.contains(SymbolFlags::ClassName) && flags.is_const());
        assert_eq!(resolved(analysis, "C"), [Some(inner), Some(outer)]);
    });
}

#[test]
fn a_catch_parameter_and_a_var_of_its_name_are_two_symbols() {
    analyze("try {} catch (e) { var e = 1; e; } e;", |analysis| {
        let [parameter, var] = symbols(analysis, "e")[..] else {
            panic!("two symbols named e");
        };
        assert!(
            analysis
                .symbol_flags(parameter)
                .contains(SymbolFlags::CatchVariable)
        );
        assert!(analysis.symbol_flags(var).is_var());
        assert_eq!(analysis.symbol_scope_id(var), analysis.root_scope_id());
        // In the block the name is the parameter, outside it the `var`.
        assert_eq!(resolved(analysis, "e"), [Some(parameter), Some(var)]);
    });
}

#[test]
fn a_block_function_in_sloppy_code_is_a_block_binding_and_a_var() {
    analyze("{ function f() {} } f;", |analysis| {
        let [block, var] = symbols(analysis, "f")[..] else {
            panic!("two symbols named f");
        };
        assert!(analysis.symbol_flags(block).contains(SymbolFlags::AnnexB));
        assert_ne!(analysis.symbol_scope_id(block), analysis.root_scope_id());
        assert_eq!(analysis.annex_b_var(block), Some(var));
        assert_eq!(analysis.annex_b_vars().collect::<Vec<_>>(), [(block, var)]);
        assert!(analysis.symbol_flags(var).contains(SymbolFlags::AnnexBVar));
        assert!(analysis.symbol_flags(var).is_var());
        assert_eq!(analysis.symbol_scope_id(var), analysis.root_scope_id());
        assert_eq!(resolved(analysis, "f"), [Some(var)]);
    });
    analyze("'use strict'; { function f() {} } f;", |analysis| {
        let [block] = symbols(analysis, "f")[..] else {
            panic!("one symbol named f");
        };
        assert_eq!(analysis.annex_b_var(block), None);
        assert_eq!(resolved(analysis, "f"), [None]);
    });
}

#[test]
fn a_block_function_is_no_var_where_a_lexical_binding_is_between() {
    for text in [
        "let f; { function f() {} }",
        "{ let f; { function f() {} } }",
        "{ function f() {} } let f;",
        "{ { function f() {} } function f() {} }",
        "(function (f) { { function f() {} } });",
        "try {} catch ([f]) { { function f() {} } }",
    ] {
        analyze(text, |analysis| {
            let innermost = *symbols(analysis, "f")
                .iter()
                .filter(|symbol| {
                    analysis
                        .symbol_flags(**symbol)
                        .contains(SymbolFlags::Function)
                })
                .max_by_key(|symbol| analysis.symbol_scope_id(**symbol))
                .unwrap();
            assert_eq!(analysis.annex_b_var(innermost), None, "{text}");
        });
    }
}

#[test]
fn a_block_function_named_as_a_var_shares_the_var() {
    analyze("var f; { function f() {} }", |analysis| {
        let [var, block] = symbols(analysis, "f")[..] else {
            panic!("two symbols named f");
        };
        assert_eq!(analysis.annex_b_var(block), Some(var));
        assert!(!analysis.symbol_flags(var).contains(SymbolFlags::AnnexBVar));
    });
}

#[test]
fn a_function_in_an_if_clause_is_a_block_function() {
    analyze("if (1) function f() {} f;", |analysis| {
        let [block, var] = symbols(analysis, "f")[..] else {
            panic!("two symbols named f");
        };
        assert_eq!(analysis.annex_b_var(block), Some(var));
        assert_eq!(resolved(analysis, "f"), [Some(var)]);
    });
}

#[test]
fn for_var_in_keeps_its_initialiser_in_sloppy_code() {
    analyze("for (var x = 1 in {}) ; x;", |analysis| {
        let [x] = symbols(analysis, "x")[..] else {
            panic!("one symbol named x");
        };
        assert!(analysis.symbol_flags(x).is_var());
        assert_eq!(resolved(analysis, "x"), [Some(x)]);
    });
    let source = Source::new("'use strict'; for (var x = 1 in {}) ;").unwrap();
    let arena = Arena::new();
    assert!(
        parse(
            &arena,
            &source,
            Goal::Script,
            &Context::default(),
            &mut Unbounded
        )
        .is_err()
    );
}

#[test]
fn a_reference_from_another_function_marks_the_symbol_captured() {
    let text = "var a = 1, b = 2; { let c; let d = () => c; d; } function f() { return a; } b;";
    analyze(text, |analysis| {
        let captured = |name: &str| analysis.captured(symbols(analysis, name)[0]);
        assert!(captured("a") && captured("c"));
        assert!(!captured("b") && !captured("d") && !captured("f"));
    });
}

#[test]
fn scopes_with_a_direct_eval_or_inside_with_are_marked() {
    let text = "function f() { eval('x'); }
        function g() { (0, eval)('x'); eval?.('x'); }
        function h() { with ({}) { (function () {}); } }";
    analyze(text, |analysis| {
        let root = Some(analysis.root_scope_id());
        let functions: Vec<_> = (0..analysis.scopes_len())
            .map(ScopeId::new)
            .filter(|scope| analysis.scope_flags(*scope).is_function())
            .filter(|scope| analysis.scope_parent_id(*scope) == root)
            .collect();
        let [f, g, _] = functions[..] else {
            panic!("three functions at the top: {functions:?}");
        };
        assert!(analysis.scope_flags(f).contains(ScopeFlags::ContainsEval));
        assert!(!analysis.scope_flags(g).contains(ScopeFlags::ContainsEval));
        let calls: Vec<ScopeId> = analysis.eval_calls().iter().map(|call| call.1).collect();
        assert_eq!(calls, [f]);
        // Every scope inside the `with`'s body, the function expression's among them, and
        // nothing else.
        let scopes = || (0..analysis.scopes_len()).map(ScopeId::new);
        let with = scopes().find(|scope| analysis.scope_flags(*scope).contains(ScopeFlags::With));
        let with = with.unwrap();
        for scope in scopes() {
            let inside = scope != with && analysis.ancestors(scope).any(|around| around == with);
            let flags = analysis.scope_flags(scope);
            assert_eq!(flags.contains(ScopeFlags::InWith), inside, "{scope:?}");
        }
        assert!(scopes().any(|scope| {
            let flags = analysis.scope_flags(scope);
            flags.is_function() && flags.contains(ScopeFlags::InWith)
        }));
    });
}

#[test]
fn a_direct_eval_in_an_arrow_s_parameters_is_in_the_arrow_s_scope() {
    let text = "eval('1'); var f = (a = eval('2'), b = (c = eval('3')) => c) => a;
        var g = async (a = eval('4')) => a; var h = (eval('5'), 1);";
    analyze(text, |analysis| {
        let root = analysis.root_scope_id();
        let arrows: Vec<ScopeId> = (0..analysis.scopes_len())
            .map(ScopeId::new)
            .filter(|scope| analysis.scope_flags(*scope).is_arrow())
            .collect();
        // The inner arrow's scope is made first, its parameters read before the outer's.
        let [inner, f, g] = arrows[..] else {
            panic!("three arrows: {arrows:?}");
        };
        assert_eq!(analysis.scope_parent_id(inner), Some(f));
        let calls: Vec<ScopeId> = analysis.eval_calls().iter().map(|call| call.1).collect();
        assert_eq!(calls, [root, f, inner, g, root]);
        for arrow in [f, inner, g] {
            assert!(
                analysis
                    .scope_flags(arrow)
                    .contains(ScopeFlags::ContainsEval)
            );
        }
    });
}

#[test]
fn arguments_in_a_function_is_its_own_whatever_the_functions_around_declare() {
    let text = "function f() { var arguments;
            (function () { arguments; })(); (() => arguments)(); }";
    analyze(text, |analysis| {
        let [var] = symbols(analysis, "arguments")[..] else {
            panic!("one var named arguments");
        };
        // The function expression's own; the arrow's is the var around it.
        assert_eq!(resolved(analysis, "arguments"), [None, Some(var)]);
    });
}

#[test]
fn a_block_function_named_arguments_has_no_twin_in_a_function() {
    analyze(
        "function f() { { function arguments() {} } } { function arguments() {} }",
        |analysis| {
            let twins: Vec<_> = analysis.annex_b_vars().collect();
            // Only the one at the top of the script.
            assert_eq!(twins.len(), 1, "{twins:?}");
            let (_, twin) = twins[0];
            assert_eq!(analysis.symbol_scope_id(twin), analysis.root_scope_id());
        },
    );
}

/// A budget that counts the units charged.
#[derive(Default)]
struct Counting(u64);

impl Budget for Counting {
    fn take(&mut self, _: usize) -> Result<(), Exhausted> {
        Ok(())
    }

    fn charge(&mut self, units: u64) -> Result<(), Exhausted> {
        self.0 += units;
        Ok(())
    }
}

#[test]
fn resolving_charges_a_unit_a_scope_walked() {
    // The units beyond the lexer's unit a byte: a unit a scope each reference's resolution
    // walks, and a unit a binding declared.
    let analysis_units = |text: &str| {
        let source = Source::new(text).unwrap();
        let arena = Arena::new();
        let mut budget = Counting::default();
        parse(
            &arena,
            &source,
            Goal::Script,
            &Context::default(),
            &mut budget,
        )
        .unwrap();
        budget.0 - text.len() as u64
    };
    assert_eq!(analysis_units("x;"), 1);
    assert_eq!(analysis_units("x; x;"), 2);
    assert_eq!(analysis_units("{{{{ x; }}}}"), 5);
    assert_eq!(analysis_units("var a; a;"), 2);
    assert_eq!(analysis_units("let a; {{ a; }}"), 4);
}
