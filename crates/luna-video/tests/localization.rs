//! Translated video states in a live accessibility tree.

use luna_ecs::Entity;
use luna_i18n::I18nModule;
use luna_ui::{a11y, testing::UiTestApp, text};
use luna_video::{UiVideo, VideoModule};

/// The UI harness with `luna.i18n` over a project whose English table names a stopped video
/// player's state `word`, read again every millisecond; a video player and a label under the
/// screen root, and a reader's copy of the tree. Returns the harness, the project's root, the
/// player and the reader's copy.
fn reader_over_a_table(word: &str) -> (UiTestApp, std::path::PathBuf, Entity, a11y::A11yTree) {
    let root = std::env::temp_dir().join(format!("luna-strings-{word}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("strings")).unwrap();
    write_table(&root, word);
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut ui = UiTestApp::new();
    ui.app.add_module(I18nModule::default()).unwrap();
    ui.app.add_module(luna_scene::SceneModule).unwrap();
    let assets = luna_scene::AssetsModule::new(root.to_str().unwrap());
    ui.app.add_module(assets).unwrap();
    ui.app.add_module(VideoModule).unwrap();
    // Set before the first frame, whose watch would otherwise wait the default interval.
    let s = ui.app.registry.find_singleton(luna_scene::ASSETS).unwrap();
    ui.get_mut::<luna_scene::AssetSettings>(s).watch_ms = 1;
    let screen = ui.root;
    let video = ui.spawn("video_player", screen);
    let label = ui.spawn("label", screen);
    text::set_text(ui.registry(), label, "Credits");
    ui.step();
    let services = luna_platform_module::services(ui.registry()).unwrap();
    services.activate_a11y();
    ui.input(vec![]);
    let mut mirror = a11y::A11yTree::default();
    for u in services.take_a11y_updates() {
        mirror.apply(u);
    }
    assert_eq!(mirror.node(video).value(), Some(word));
    (ui, root, video, mirror)
}

fn write_table(root: &std::path::Path, word: &str) {
    let table = format!("[video.a11y.stopped]\ntext = \"{word}\"\n");
    std::fs::write(root.join("strings/en.strings"), table).unwrap();
}

/// Two frames after the watch's interval.
fn two_frames(ui: &mut UiTestApp) {
    std::thread::sleep(std::time::Duration::from_millis(5));
    ui.step();
    ui.step();
}

#[test]
fn a_reader_hears_the_words_of_a_table_replaced_while_the_language_stays() {
    let (mut ui, root, video, mut mirror) = reader_over_a_table("stopped");
    let services = luna_platform_module::services(ui.registry()).unwrap();
    write_table(&root, "halted");
    two_frames(&mut ui);
    let words = luna_i18n::text(
        ui.registry(),
        "video.a11y.stopped",
        luna_i18n::Args::default(),
    );
    assert_eq!(words, "halted");
    assert_eq!(ui.a11y_tree().node(video).value(), Some("halted"));
    let updates = services.take_a11y_updates();
    let sent: Vec<a11y::accesskit::NodeId> = updates
        .iter()
        .flat_map(|u| u.nodes.iter().map(|n| n.0))
        .collect();
    assert_eq!(
        sent,
        [a11y::node_id(video)],
        "only the node whose words changed"
    );
    for u in updates {
        mirror.apply(u);
    }
    assert_eq!(mirror.node(video).value(), Some("halted"));
    assert_eq!(
        mirror,
        ui.a11y_tree(),
        "the reader holds what the UI says now"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_reader_is_sent_nothing_without_a_table_change_or_a_switch() {
    let (mut ui, root, _, _) = reader_over_a_table("still");
    let services = luna_platform_module::services(ui.registry()).unwrap();
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        ui.step();
        let stats = ui.app.invoke("ui.stats", serde_json::json!({})).unwrap();
        assert_eq!(
            stats["a11y"]["described"], 0,
            "an unchanged frame describes no node again: {stats:#}"
        );
    }
    assert!(
        services.take_a11y_updates().is_empty(),
        "an unchanged frame sends nothing"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_reader_speaks_video_states_in_the_players_language() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(I18nModule::default()).unwrap();
    ui.app.add_module(VideoModule).unwrap();
    luna_i18n::set_language(ui.registry(), "zh-CN").unwrap();
    let player = ui.spawn("video_player", ui.root);
    for (playing, paused, value) in [
        (false, false, "已停止"),
        (true, false, "正在播放"),
        (true, true, "已暂停"),
    ] {
        let video = ui.get_mut::<UiVideo>(player);
        (video.playing, video.paused) = (playing, paused);
        ui.step();
        assert_eq!(ui.a11y_tree().node(player).value(), Some(value));
    }
}
