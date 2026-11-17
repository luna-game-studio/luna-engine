//! A module's record: its requests with their attributes in source order, and its import
//! and export entries as ECMA-262's tables have them.

use luna_js::syntax::module::{ExportEntry, ExportImportName, ImportName, ModuleRecord};
use luna_js::syntax::{Arena, Context, Goal, Source, Unbounded, parse};

/// The record of the module `text`, given to `check`.
fn record(text: &str, check: impl FnOnce(&ModuleRecord)) {
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let parsed = parse(
        &arena,
        &source,
        Goal::Module,
        &Context::default(),
        &mut Unbounded,
    )
    .unwrap_or_else(|error| panic!("{text}: {error:?}"));
    let record = ModuleRecord::new(&arena, &mut Unbounded, &parsed.program).unwrap();
    check(&record);
}

fn text(units: &[u16]) -> String {
    String::from_utf16(units).unwrap()
}

/// An export entry as text: `export_name local_name request import_name`, `-` for none.
fn entry(entry: &ExportEntry) -> String {
    let name = |name: Option<&str>| name.unwrap_or("-").to_string();
    let import = match entry.import_name {
        None => "-".to_string(),
        Some(ExportImportName::Name(name)) => name.name.to_string(),
        Some(ExportImportName::All) => "all".to_string(),
        Some(ExportImportName::AllButDefault) => "all-but-default".to_string(),
    };
    format!(
        "{} {} {} {import}",
        name(entry.export_name.map(|name| name.name)),
        name(entry.local_name.map(|name| name.name)),
        entry
            .request
            .map_or("-".to_string(), |request| request.to_string()),
    )
}

#[test]
fn the_record_lists_requests_with_attributes_in_source_order() {
    let module = "import a from './a.js';
        import './b.js' with { type: 'json' };
        export * from './c.js';
        import { x } from './a.js';
        import y from './a.js' with { 'type': 'json' };
        export { z } from './b.js' with { type: 'json' };
        import('./dynamic.js');";
    record(module, |record| {
        let requests: Vec<(String, Vec<(String, String)>)> = record
            .requests
            .iter()
            .map(|request| {
                let attributes = request.attributes.iter();
                let attributes = attributes.map(|(key, value)| (text(key), text(value)));
                (text(request.specifier), attributes.collect())
            })
            .collect();
        let json = || vec![("type".to_string(), "json".to_string())];
        assert_eq!(
            requests,
            [
                ("./a.js".to_string(), vec![]),
                ("./b.js".to_string(), json()),
                ("./c.js".to_string(), vec![]),
                ("./a.js".to_string(), json()),
            ]
        );
    });
}

#[test]
fn import_and_export_entries_match_ecma_262_s_tables() {
    // The examples of ECMA-262's tables 61 and 62, and a re-exported import.
    let module = "import v from 'mod';
        import * as ns from 'mod';
        import { x } from 'mod';
        import { x as w } from 'mod';
        export var v2;
        export default function f() {}
        export { x }; export { ns }; export { v2 as v3 };
        export { x as y } from 'mod2'; export * from 'mod3'; export * as all from 'mod4';";
    record(module, |record| {
        let imports: Vec<String> = record
            .imports
            .iter()
            .map(|import| {
                let name = match import.import_name {
                    ImportName::Name(name) => name.name,
                    ImportName::Namespace => "namespace-object",
                };
                format!("{} {name} {}", import.request, import.local_name.name)
            })
            .collect();
        assert_eq!(
            imports,
            ["0 default v", "0 namespace-object ns", "0 x x", "0 x w"]
        );
        let locals: Vec<String> = record.local_exports.iter().map(entry).collect();
        assert_eq!(locals, ["v2 v2 - -", "default f - -", "v3 v2 - -"]);
        // A namespace imported and exported is exported as `export * as` would.
        let indirect: Vec<String> = record.indirect_exports.iter().map(entry).collect();
        assert_eq!(
            indirect,
            ["x - 0 x", "ns - 0 all", "y - 1 x", "all - 3 all"]
        );
        let stars: Vec<String> = record.star_exports.iter().map(entry).collect();
        assert_eq!(stars, ["- - 2 all-but-default"]);
    });
    record("export default 42; ", |record| {
        let locals: Vec<String> = record.local_exports.iter().map(entry).collect();
        assert_eq!(locals, ["default *default* - -"]);
    });
    record("export default class {}", |record| {
        let locals: Vec<String> = record.local_exports.iter().map(entry).collect();
        assert_eq!(locals, ["default *default* - -"]);
    });
}

#[test]
fn string_export_names_are_kept() {
    let module = "var a; export { a as 'a-b', a as '\\u0061\\u{62}c' };
        import { 'x y' as b } from 'm'; export * as '\\u{1F600}' from 'm';";
    record(module, |record| {
        let locals: Vec<String> = record.local_exports.iter().map(entry).collect();
        assert_eq!(locals, ["a-b a - -", "abc a - -"]);
        let ImportName::Name(imported) = record.imports[0].import_name else {
            panic!("a name");
        };
        assert_eq!(imported.name, "x y");
        assert_eq!(entry(&record.indirect_exports[0]), "\u{1F600} - 0 all");
    });
}

#[test]
fn source_phase_imports_do_not_parse() {
    for module in [
        "import source x from 'm';",
        "import defer * as ns from 'm';",
        "import.source('m');",
        "import.defer('m');",
    ] {
        let source = Source::new(module).unwrap();
        let arena = Arena::new();
        let parsed = parse(
            &arena,
            &source,
            Goal::Module,
            &Context::default(),
            &mut Unbounded,
        );
        assert!(parsed.is_err(), "{module}");
    }
}
