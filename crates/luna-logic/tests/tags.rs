use luna_ecs::{Entity, World};
use luna_logic::*;

fn tagged(world: &mut World, names: &[&str]) -> Entity {
    let mut tags = Tags::default();
    for n in names {
        assert!(tags.insert(world.intern(n)));
    }
    world.spawn((tags,))
}

fn matching(world: &mut World, q: &TagQuery) -> Vec<Entity> {
    let mut out = Vec::new();
    world.query::<(Entity, &Tags)>().for_each(world, |(e, t)| {
        if q.matches(t) {
            out.push(e)
        }
    });
    out
}

#[test]
fn a_tag_query_matches_whole_subtrees() {
    let mut w = World::new();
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
    let mut w = World::new();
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
