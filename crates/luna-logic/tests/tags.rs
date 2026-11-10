use luna_ecs::{Entity, Registry};
use luna_logic::*;

fn tagged(registry: &mut Registry, names: &[&str]) -> Entity {
    let mut tags = Tags::default();
    for n in names {
        assert!(tags.insert(registry.intern(n)));
    }
    registry.spawn((tags,))
}

fn matching(registry: &mut Registry, q: &TagQuery) -> Vec<Entity> {
    let mut out = Vec::new();
    registry
        .query::<(Entity, &Tags)>()
        .for_each(registry, |(e, t)| {
            if q.matches(t) {
                out.push(e)
            }
        });
    out
}

#[test]
fn a_tag_query_matches_whole_subtrees() {
    let mut w = Registry::new();
    let burning_player = tagged(&mut w, &["status.burning.hot", "team.player"]);
    let frozen = tagged(&mut w, &["status.frozen"]);
    let player = tagged(&mut w, &["team.player"]);

    let q = TagQuery::new().all(&w, "status").none(&w, "status.frozen");
    assert_eq!(matching(&mut w, &q), [burning_player]);
    let q = TagQuery::new().any(&w, "team").any(&w, "status.frozen");
    assert_eq!(matching(&mut w, &q), [burning_player, frozen, player]);
    let q = TagQuery::new()
        .all(&w, "status.burning")
        .all(&w, "team.player");
    assert_eq!(matching(&mut w, &q), [burning_player]);
    let q = TagQuery::new().all(&w, "never.interned");
    assert!(matching(&mut w, &q).is_empty());
}

#[test]
fn tags_stay_sorted_without_duplicates_up_to_their_capacity() {
    let mut w = Registry::new();
    let names: Vec<_> = (0..TAGS_MAX + 1)
        .map(|i| w.intern(&format!("t{i}")))
        .collect();
    let mut tags = Tags::default();
    for &s in names.iter().rev().skip(1) {
        assert!(tags.insert(s));
    }
    assert!(tags.insert(names[0]), "already there");
    assert!(!tags.insert(names[TAGS_MAX]), "full");
    assert!(tags.iter().eq(names[..TAGS_MAX].iter().copied()));
    assert!(tags.remove(names[3]) && !tags.has(names[3]) && !tags.remove(names[3]));
    assert!(tags.insert(names[TAGS_MAX]) && tags.has(names[TAGS_MAX]));
}

#[test]
fn an_entity_holds_any_number_of_tags_and_registry_aware_reads_see_them_all() {
    let mut w = Registry::new();
    let e = w.spawn_empty();
    let names: Vec<_> = (0..TAGS_MAX + 5)
        .map(|i| w.intern(&format!("t.n{i}")))
        .collect();
    for &s in &names {
        assert!(add_tag(&mut w, e, s));
    }
    assert!(add_tag(&mut w, e, names[TAGS_MAX + 2]), "already there");
    assert!(names.iter().all(|&s| has_tag(&w, e, s)));
    let held = |w: &Registry| {
        let mut v: Vec<_> = tags_of(w, e).collect();
        v.sort();
        v
    };
    assert_eq!(held(&w), names);

    let spilled = format!("t.n{}", TAGS_MAX + 2);
    let q = TagQuery::new().all(&w, &spilled);
    assert!(q.matches_entity(&w, e));
    assert!(
        !q.matches(w.get::<Tags>(e).unwrap()),
        "`matches` sees inline tags only"
    );
    assert!(!TagQuery::new().none(&w, &spilled).matches_entity(&w, e));

    assert!(remove_tag(&mut w, e, names[0]) && !remove_tag(&mut w, e, names[0]));
    assert!(remove_tag(&mut w, e, names[TAGS_MAX + 2]));
    let mut rest = names.clone();
    rest.retain(|&s| s != names[0] && s != names[TAGS_MAX + 2]);
    assert_eq!(held(&w), rest);

    for &s in &rest {
        assert!(remove_tag(&mut w, e, s));
    }
    assert_eq!(held(&w), []);
    let blob = w.blob_id(TAGS_BLOB).unwrap();
    assert_eq!(
        w.blob(e, blob),
        None,
        "no spill blob once the tags fit inline"
    );
    w.despawn(e);
    assert!(!add_tag(&mut w, e, names[0]), "a dead entity holds no tags");
}
