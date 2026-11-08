mod common;

use luna_mcp::docs::{Index, Kind, load_corpus, split_markdown, tokenize};

const SAMPLE: &str = "# Rendering

Intro text.

## Deferred pass

G-Buffer layout.

```text
## not a heading
```

### Light pass

Lights.

## Deferred pass

Duplicate title.
";

#[test]
fn markdown_splits_at_h2_and_h3_with_slug_ids_and_breadcrumbs() {
    let sections = split_markdown("design/render.md", SAMPLE);
    let ids: Vec<&str> = sections.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "doc:design/render.md#rendering",
            "doc:design/render.md#deferred-pass",
            "doc:design/render.md#light-pass",
            "doc:design/render.md#deferred-pass-1",
        ]
    );
    assert_eq!(sections[0].title, "Rendering");
    assert_eq!(sections[2].title, "Rendering > Deferred pass > Light pass");
    assert!(sections[1].text.starts_with("## Deferred pass"));
    assert!(sections[1].text.contains("## not a heading"));
    assert!(!sections[1].text.contains("Lights."));
}

#[test]
fn slugs_keep_cjk_characters() {
    let sections = split_markdown(
        "requirements.md",
        "# 需求\n\n## R5 渲染\n\n- R5.2 延迟渲染\n",
    );
    assert_eq!(sections[1].id, "doc:requirements.md#r5-渲染");
    assert_eq!(sections[1].title, "需求 > R5 渲染");
}

#[test]
fn tokenizer_splits_identifiers_and_makes_cjk_bigrams() {
    assert_eq!(
        tokenize("render.set_debug_view"),
        ["render", "set", "debug", "view"]
    );
    assert_eq!(
        tokenize("setDebugView HTTPServer"),
        ["set", "debug", "view", "http", "server"]
    );
    assert_eq!(
        tokenize("R5.2 延迟渲染，G-Buffer"),
        ["r5", "2", "延迟", "迟渲", "渲染", "g", "buffer"]
    );
    assert_eq!(tokenize("组"), ["组"]);
}

fn index_with_catalog() -> Index {
    let sections = load_corpus(&common::docs_dir()).unwrap();
    Index::new(&sections, &common::catalog())
}

#[test]
fn corpus_includes_docs_tree_and_glossary() {
    let sections = load_corpus(&common::docs_dir()).unwrap();
    assert!(
        sections
            .iter()
            .any(|s| s.id == "doc:requirements.md#r5-渲染")
    );
    assert!(
        sections
            .iter()
            .any(|s| s.id.starts_with("doc:design/modules.md#"))
    );
    assert!(
        sections
            .iter()
            .any(|s| s.id == "doc:GLOSSARY.md#agent-access")
    );
    // The section every advanced physics capability links to.
    assert!(sections.iter().any(|s| s.id
        == "doc:design/physics.md#implementation-notes-advanced-feature-exposure"));
}

#[test]
fn chinese_query_finds_the_deferred_rendering_requirement() {
    let hits = index_with_catalog().search("延迟渲染", None, None);
    assert_eq!(hits[0].id, "doc:requirements.md#r5-渲染");
    assert_eq!(hits[0].kind, Kind::Doc);
    assert!(
        hits[0].summary.contains("R5.2 延迟渲染"),
        "{}",
        hits[0].summary
    );
}

#[test]
fn spawn_entity_finds_the_spawn_capability_first() {
    let hits = index_with_catalog().search("spawn entity", None, None);
    assert_eq!(hits[0].id, "ecs.spawn");
    assert_eq!(hits[0].kind, Kind::Capability);
    assert_eq!(
        hits[0].summary,
        "Create an entity with the given components and return its id."
    );
}

#[test]
fn hot_reload_module_finds_module_docs() {
    let hits = index_with_catalog().search("hot reload module", Some(Kind::Doc), None);
    let top: Vec<&str> = hits.iter().take(5).map(|h| h.id.as_str()).collect();
    assert!(
        top.iter().any(|id| id.starts_with("doc:design/modules.md#")
            || id.starts_with("doc:guides/module-authoring.md#")),
        "{top:?}"
    );
}

#[test]
fn identifier_parts_match_capability_ids() {
    let hits = index_with_catalog().search("debug view", Some(Kind::Capability), None);
    assert_eq!(hits[0].id, "render.set_debug_view");
}

#[test]
fn exact_id_ranks_first() {
    let index = index_with_catalog();
    assert_eq!(index.search("ecs.despawn", None, None)[0].id, "ecs.despawn");
    assert_eq!(
        index.search("doc:design/modules.md#app", None, None)[0].id,
        "doc:design/modules.md#app"
    );
}

#[test]
fn kind_and_module_filters_restrict_hits() {
    let index = index_with_catalog();
    let docs = index.search("entity", Some(Kind::Doc), None);
    assert!(!docs.is_empty() && docs.iter().all(|h| h.kind == Kind::Doc));
    for module in ["render", "luna.renderer"] {
        let render = index.search("entity view", None, Some(module));
        let ids: Vec<&str> = render.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["render.set_debug_view"], "{module}");
    }
    assert!(index.search("entity view", None, Some("luna")).is_empty());
}

#[test]
fn unknown_words_find_nothing() {
    assert!(index_with_catalog().search("zzqxv", None, None).is_empty());
}
