use luna_abi::status;
use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Entity, Stage, SystemDesc};
use luna_renderer::{Backend, RendererConfig, RendererModule, Target, UiDrawData};
use luna_ui::api::{DrawSet, EventEmit, EventQueue, ThemeResolve, ui_api};
use luna_ui::draw::{DRAW_BLOB, DrawList};
use luna_ui::events::{self, CAUSE_AGENT, CAUSE_API, CAUSE_KEY};
use luna_ui::style::{self, DATA_COLOR, DATA_FONT, DATA_FONT_SIZE, ThemeValue};
use luna_ui::testing::UiTestApp;
use luna_ui::{UiDrawRequest, UiPlace, spawn};
use serde_json::json;

struct PrepareLayout(Entity);

impl Module for PrepareLayout {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.prepare_layout", "1.0.0").requires(luna_ui::UI, "*")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let prepare = SystemDesc {
            exclusive: true,
            before: vec![luna_ui::LAYOUT.into()],
            ..SystemDesc::new("test.prepare_layout", Stage::PostUpdate)
        };
        let node = self.0;
        ctx.system::<()>(prepare, move |w, _| {
            w.get_mut::<UiPlace>(node).unwrap().min_size = [30.0, 20.0];
        })?;
        Ok(())
    }
}

#[test]
fn a_module_feeding_layout_gets_a_size_event_in_the_same_frame() {
    let mut harness = UiTestApp::new();
    let node = spawn(&mut harness.app.registry, "control", Some(harness.root)).unwrap();
    let kind = harness.registry().intern("minimum_size_changed").0;
    let mut cursor = events::cursor(harness.registry());
    harness.app.add_module(PrepareLayout(node)).unwrap();

    harness.step();

    assert_eq!(harness.size(node), [30.0, 20.0]);
    assert!(
        events::read(&harness.app.registry, &mut cursor)
            .unwrap()
            .iter()
            .any(|(event, _)| event.source == Some(node) && event.kind == kind)
    );
}

#[test]
fn the_draw_encoder_publishes_the_same_primitives_as_a_rust_draw_list() {
    let mut harness = UiTestApp::new();
    harness
        .app
        .add_module(RendererModule::new(RendererConfig {
            backend: Backend::Null,
            target: Target::Offscreen {
                width: 64,
                height: 64,
            },
            ..RendererConfig::default()
        }))
        .unwrap();
    let node = spawn(&mut harness.app.registry, "control", Some(harness.root)).unwrap();
    let request = harness.app.registry.register_blob("test::draw_request");
    let api = harness.app.api(ui_api::NAME).unwrap();
    let input = DrawSet {
        node: Some(node),
        source: Some(node),
        blob: request.0,
    };
    let publish = |harness: &mut UiTestApp, bytes: &[u8]| {
        assert!(harness.app.registry.set_blob(node, request, bytes));
        ui_api::draw_set(&api, &mut harness.app.registry, &input)
    };
    let commands = json!([
        {"op": "set_transform", "matrix": [1, 0, 0, 1, 2, 3]},
        {"op": "rect", "rect": [0, 0, 10, 12], "color": [1, 0, 0, 1], "filled": true, "width": -1, "aa": false},
        {"op": "polygon", "points": [[1, 1], [5, 1], [3, 5]], "colors": [[0, 1, 0, 1]]}
    ]);
    assert!(publish(&mut harness, commands.to_string().as_bytes()).is_ok());
    let mut expected = DrawList::new();
    expected
        .set_transform([1.0, 0.0, 0.0, 1.0, 2.0, 3.0])
        .rect(
            [0.0, 0.0, 10.0, 12.0],
            [1.0, 0.0, 0.0, 1.0],
            true,
            -1.0,
            false,
        )
        .polygon(
            &[[1.0, 1.0], [5.0, 1.0], [3.0, 5.0]],
            &[[0.0, 1.0, 0.0, 1.0]],
            &[],
            None,
        );
    let blob = harness.app.registry.blob_id(DRAW_BLOB).unwrap();
    assert_eq!(
        harness.app.registry.blob(node, blob),
        Some(expected.to_bytes().as_slice())
    );

    for bad in [
        br#"[{"op":"set_transform","matrix":[1,0,0,1,0,0]},{"op":"nope"}]"#.as_slice(),
        br#"[{"op":"set_transform","matrix":[1,0,0,1,1e100,0]}]"#,
        br#"[{"op":"primitive","points":[[0,0],[1,1]],"colors":[[1,1,1,1]],"uvs":[[1,1]]}]"#,
    ] {
        assert_eq!(publish(&mut harness, bad), Err(status::INVALID));
        assert_eq!(
            harness.app.registry.blob(node, blob),
            Some(expected.to_bytes().as_slice())
        );
    }
    let too_long = json!([{"op": "polyline", "points": vec![[1, 1]; 33_000], "colors": [], "width": 2, "aa": false}]);
    assert_eq!(
        publish(&mut harness, too_long.to_string().as_bytes()),
        Err(status::INVALID)
    );
    harness.input(vec![]);
    assert_eq!(
        UiDrawData::read(&harness.app.registry, harness.root)
            .order
            .len(),
        2
    );

    let channel = harness
        .app
        .registry
        .channel_id("luna-ui::UiDrawRequest")
        .unwrap();
    use luna_ecs::Component;
    let desc = UiDrawRequest::descriptor();
    let record =
        luna_ecs::__private::field_bytes(&UiDrawRequest { node: Some(node) }, &desc.fields);
    harness
        .app
        .registry
        .send_event(channel, &record, b"[]")
        .unwrap();
    harness.input(vec![]);
    assert!(
        UiDrawData::read(&harness.app.registry, harness.root)
            .order
            .is_empty()
    );
}

#[test]
fn event_calls_use_the_ui_log_and_the_frame_s_coalescing() {
    let mut harness = UiTestApp::new();
    let parent = spawn(&mut harness.app.registry, "control", Some(harness.root)).unwrap();
    let child = spawn(&mut harness.app.registry, "control", Some(parent)).unwrap();
    let gone = spawn(&mut harness.app.registry, "control", Some(parent)).unwrap();
    let w = &mut harness.app.registry;
    let mut cursor = events::cursor(w);
    let immediate = w.intern("test.immediate").0;
    let pending = w.intern("test.pending").0;
    let payload = w.register_blob("test::event_payload");
    w.set_blob(parent, payload, b"details".as_slice());
    let api = harness.app.api(ui_api::NAME).unwrap();
    let w = &mut harness.app.registry;
    let output = ui_api::event_emit(
        &api,
        &mut *w,
        &EventEmit {
            source: Some(parent),
            item: Some(child),
            kind: immediate,
            cause: CAUSE_AGENT,
            i: [17, 0],
            payload_node: Some(parent),
            payload_blob: payload.0,
            ..Default::default()
        },
    )
    .unwrap();
    let [(ev, data)] = events::read(w, &mut cursor).unwrap().try_into().unwrap();
    assert_eq!(
        (ev.seq, ev.source, ev.item, ev.kind, ev.cause),
        (
            output.seq,
            Some(parent),
            Some(child),
            immediate,
            CAUSE_AGENT
        )
    );
    assert_eq!((ev.i[0], data.as_ref()), (17, b"details".as_slice()));

    assert!(events::queue(w, "test.pending", CAUSE_KEY, child));
    for (source, cause) in [(parent, CAUSE_API), (child, CAUSE_AGENT), (gone, CAUSE_API)] {
        assert!(
            ui_api::event_queue(
                &api,
                &mut *w,
                &EventQueue {
                    source: Some(source),
                    kind: pending,
                    cause
                }
            )
            .is_ok()
        );
    }
    assert!(events::read(w, &mut cursor).unwrap().is_empty());
    w.despawn(gone);
    harness.input(vec![]);
    let w = &harness.app.registry;
    let found: Vec<_> = events::read(w, &mut cursor)
        .unwrap()
        .into_iter()
        .filter_map(|(event, data)| {
            (event.kind == pending).then_some((event.source, event.cause, event.frame, data.len()))
        })
        .collect();
    let current = w.find_singleton(luna_ecs::CORE).unwrap();
    let frame = w.get::<luna_ecs::Time>(current).unwrap().frame;
    assert_eq!(
        found,
        [
            (Some(parent), CAUSE_API, frame, 0),
            (Some(child), CAUSE_KEY, frame, 0)
        ]
    );
    harness.input(vec![]);
    assert!(
        !events::read(&harness.app.registry, &mut cursor)
            .unwrap()
            .into_iter()
            .any(|(ev, _)| ev.kind == pending)
    );
}

#[test]
fn the_chunk_theme_lookup_resolves_overrides_and_fallbacks() {
    let mut harness = UiTestApp::new();
    let app = &mut harness.app;
    let node = spawn(&mut app.registry, "button", Some(harness.root)).unwrap();
    let item = app.registry.intern("the_value").0;
    let alternate = app.registry.intern("Label").0;
    style::set_override(
        &mut app.registry,
        node,
        "the_value",
        ThemeValue::Color([0.5, 0.25, 0.0, 1.0]),
    )
    .unwrap();
    let api = app.api(ui_api::NAME).unwrap();
    let lookup = |data_type: u8, theme_type: u32| {
        ui_api::theme_resolve(
            &api,
            &app.registry,
            &ThemeResolve {
                node: Some(node),
                item,
                theme_type,
                data_type,
            },
        )
        .unwrap()
    };
    assert_eq!(lookup(DATA_COLOR, 0).color, [0.5, 0.25, 0.0, 1.0]);
    assert_eq!(lookup(DATA_COLOR, alternate).color, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(lookup(DATA_FONT_SIZE, 0).value, 16);
    let font: Entity = lookup(DATA_FONT, 0).entity.unwrap();
    assert!(app.registry.get::<luna_ui::text::UiFont>(font).is_some());
    let mut input = [0; 24];
    input[..8].copy_from_slice(&node.to_bits().to_ne_bytes());
    input[8..12].copy_from_slice(&item.to_ne_bytes());
    input[16] = DATA_FONT;
    let mut output = [0xff; 32];
    assert_eq!(
        api.call_raw(8, (&app.registry).into(), &input, &mut output),
        status::OK
    );
    assert_eq!(output[20..24], [0; 4]);
}
