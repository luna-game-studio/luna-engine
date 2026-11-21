use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::{UiCanvas, UiRect};
use luna_ui_kit::{UiFoldable, UiKitModule, part, spawn_foldable};

fn app() -> UiTestApp {
    let mut ui = UiTestApp::new();
    ui.app.add_module(UiKitModule).unwrap();
    ui
}

fn center(ui: &UiTestApp, node: Entity) -> [f32; 2] {
    let rect = ui.get::<UiRect>(node);
    let [_, _, _, _, x, y] = ui.get::<luna_ui::UiGlobal>(node).xform;
    [x + rect.size[0] / 2.0, y + rect.size[1] / 2.0]
}

#[test]
fn clicking_the_title_folds_the_content_and_emits_the_new_state() {
    let mut ui = app();
    let root = ui.root;
    let foldable = spawn_foldable(ui.registry(), Some(root), "Advanced").unwrap();
    let title = part(ui.registry(), foldable, "title").unwrap();
    let content = part(ui.registry(), foldable, "content").unwrap();
    ui.spawn("label", content);
    ui.step();

    ui.click(center(&ui, title));
    assert!(ui.get::<UiFoldable>(foldable).folded);
    assert!(!ui.get::<UiCanvas>(content).visible);
    let kind = ui.registry().intern("luna.ui_kit.foldable.folded").0;
    assert!(ui.events().iter().any(|(event, _)| {
        event.kind == kind && event.source == Some(foldable) && event.i[0] == 1
    }));
}
