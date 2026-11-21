//! The same input and observations for user-defined widgets in Rust, JavaScript, C and a prefab.

use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use luna::luna_platform_module::{INPUT_MOUSE_BUTTON, INPUT_PRESSED};
use luna::luna_script::{ScriptHost, ScriptSettings};
use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_capi::*;
use luna_ecs::{Component, Entity, Registry, Stage, component};
use luna_mcp::link::{EngineLink, LinkConfig};
use luna_mcp::server::Bridge;
use luna_scene::{AssetsModule, SceneModule};
use luna_ui::draw::{DrawList, set_draw};
use luna_ui::events;
use luna_ui::text::set_text;
use luna_ui::{
    MOUSE_IGNORE, NODE_PART, UiArranger, UiInputLog, UiKind, UiKindDef, UiModule, UiMouse, UiNode,
    UiPart, UiPlace, screen_root, set_screen_size, spawn,
};
use serde_json::{Value, json};
use tokio::runtime::{Builder, Runtime};

component! {
    #[derive(Default)]
    pub struct ClickCount { pub count: u32 }
}

struct RustWidgets;

impl Module for RustWidgets {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.rust_widget", "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let w = ctx.registry();
        let screen = screen_root(w).unwrap();
        let kind = w.intern("game.rust_widget.badge").0;
        w.spawn((
            UiKindDef { name: kind },
            UiInputLog {},
            ClickCount::default(),
        ));
        let custom = spawn(w, "game.rust_widget.badge", Some(screen)).unwrap();
        w.get_mut::<UiPlace>(custom).unwrap().offsets = [10.0, 10.0, 90.0, 50.0];
        set_text(w, custom, "Rust custom");
        let mut draw = DrawList::new();
        draw.circle([40.0, 20.0], 18.0, [0.2, 0.7, 0.4, 1.0], true, -1.0, true);
        set_draw(w, custom, &draw);

        let assembled = spawn(w, "control", Some(screen)).unwrap();
        w.get_mut::<UiPlace>(assembled).unwrap().offsets = [10.0, 70.0, 90.0, 110.0];
        w.insert(assembled, (ClickCount::default(),));
        let part = spawn(w, "button", Some(assembled)).unwrap();
        w.get_mut::<UiPlace>(part).unwrap().offsets = [0.0, 0.0, 80.0, 40.0];
        w.get_mut::<UiNode>(part).unwrap().flags |= NODE_PART;
        let activate = w.intern("activate").0;
        w.insert(
            part,
            (UiPart {
                owner: Some(assembled),
                part: activate,
            },),
        );
        set_text(w, part, "Rust assembled");
        decorate_button(w, part);

        let mut cursor = events::cursor(w);
        let input = w.intern("input").0;
        let pressed = w.intern("pressed").0;
        ctx.add_system(Stage::Update, "game.rust_widget.update", move |w| {
            for (ev, payload) in events::read(w, &mut cursor).unwrap() {
                let Some(source) = ev.source else { continue };
                let (node, kind) = if ev.kind == input
                    && source == custom
                    && ev.i[0] == i64::from(INPUT_MOUSE_BUTTON)
                    && payload.get(12..16).is_some_and(|bytes| {
                        u32::from_ne_bytes(bytes.try_into().unwrap()) & INPUT_PRESSED == 0
                    }) {
                    (custom, "rust.clicked")
                } else if ev.kind == pressed
                    && w.get::<UiPart>(source)
                        .is_some_and(|p| p.owner == Some(assembled) && p.part == activate)
                {
                    (assembled, "rust.assembled.clicked")
                } else {
                    continue;
                };
                let state = w.get_mut::<ClickCount>(node).unwrap();
                state.count += 1;
                let count = state.count;
                let mut out = events::event(w, kind, ev.cause, node);
                out.item = (source != node).then_some(source);
                out.i[0] = i64::from(count);
                events::emit(w, out, b"click");
                events::queue(w, "rust.count_changed", ev.cause, node);
                events::queue(w, "rust.count_changed", ev.cause, node);
            }
        });
        Ok(())
    }
}

fn decorate_button(registry: &mut Registry, button: Entity) {
    let child = spawn(registry, "control", Some(button)).unwrap();
    registry.get_mut::<UiPlace>(child).unwrap().anchors = [0.0, 0.0, 1.0, 1.0];
    registry.get_mut::<UiMouse>(child).unwrap().filter = MOUSE_IGNORE;
    let mut marker = DrawList::new();
    marker.circle([8.0, 8.0], 4.0, [0.2, 0.7, 0.4, 1.0], true, -1.0, true);
    set_draw(registry, child, &marker);
}

const TEST_LIMIT: Duration = Duration::from_secs(10);

struct Mcp {
    rt: Runtime,
    link: EngineLink,
    bridge: Arc<Bridge>,
}

impl Mcp {
    fn new() -> Self {
        let rt = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let link = rt
            .block_on(EngineLink::bind(LinkConfig {
                port: 0,
                ..LinkConfig::default()
            }))
            .unwrap();
        let bridge = Arc::new(Bridge::new(link.clone()));
        Self { rt, link, bridge }
    }

    fn wait_for_engine(&self, step: &mut impl FnMut()) {
        run_until(step, "the UI capability catalog", || {
            self.link
                .catalog()
                .is_some_and(|c| c.capabilities.iter().any(|d| d.id == "ui.input.click"))
        });
    }

    fn invoke(&self, step: &mut impl FnMut(), id: &str, args: Value) -> Value {
        let bridge = self.bridge.clone();
        let request = json!({ "id": id, "args": args });
        let task = self
            .rt
            .spawn(async move { bridge.call("luna_invoke", request).await.unwrap() });
        run_until(step, id, || task.is_finished());
        let got = self.rt.block_on(task).unwrap();
        assert_ne!(got.is_error, Some(true), "{id}: {:?}", got.content);
        got.structured_content
            .unwrap_or_else(|| panic!("{id}: {:?}", got.content))
    }

    fn evaluate(&self, step: &mut impl FnMut(), code: String) -> Value {
        self.invoke(step, "script.eval", json!({ "code": code }))["value"].clone()
    }

    fn click(&self, step: &mut impl FnMut(), widget: Sample) -> u64 {
        let found = self.invoke(step, "ui.find", json!({ "text": widget.text }));
        let [node] = found["nodes"].as_array().unwrap().as_slice() else {
            panic!("expected one matching node: {found}");
        };
        let entity = node["entity"].as_u64().unwrap();
        let source = if widget.composed {
            self.invoke(step, "ui.layout.explain", json!({ "entity": entity }))["parent"]
                .as_u64()
                .unwrap()
        } else {
            entity
        };
        let click = self.invoke(step, "ui.input.click", json!({ "entity": entity }));
        assert_eq!(click["queued"], 3);

        let got = self.evaluate(
            step,
            format!(
                r#"
            import {{ UiEvent }} from "luna.ui";
            import {{ ClickCount }} from "{module}";
            import {{ fromUtf8 }} from "luna";
            const events = luna.registry.events(UiEvent, 0), seen = [], queued = [];
            for (let i = 0; i < events.len; i++) {{
              if (events.source(i) !== {source}) continue;
              const kind = luna.registry.symbolName(events.kind(i));
              if (kind === "{event}") {{
                seen.push([events.cause(i), events.item(i), Number(events.i(i, 0)),
                  fromUtf8(events.payload(i)), events.frame(i) > 0]);
              }}
              if (kind === "{changed}") queued.push(events.cause(i));
            }}
            return {{ seen, queued, count: luna.registry.get({source}, ClickCount)?.count }};
            "#,
                module = widget.module,
                event = widget.event,
                changed = widget.changed
            ),
        );
        let item = if widget.composed { entity } else { 0 };
        assert_eq!(
            got,
            json!({ "seen": [[5, item, 1, "click", true]], "queued": [5], "count": 1 }),
            "{}",
            widget.text
        );
        source
    }
}

fn run_until(step: &mut impl FnMut(), what: &str, mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + TEST_LIMIT;
    while !ready() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        step();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[derive(Copy, Clone)]
struct Sample {
    text: &'static str,
    module: &'static str,
    event: &'static str,
    changed: &'static str,
    composed: bool,
}

const RUST: [Sample; 2] = [
    Sample {
        text: "Rust custom",
        module: "game.rust_widget",
        event: "rust.clicked",
        changed: "rust.count_changed",
        composed: false,
    },
    Sample {
        text: "Rust assembled",
        module: "game.rust_widget",
        event: "rust.assembled.clicked",
        changed: "rust.count_changed",
        composed: true,
    },
];
const SCRIPT: [Sample; 3] = [
    Sample {
        text: "Script custom",
        module: "game.js_widget",
        event: "js.clicked",
        changed: "js.count_changed",
        composed: false,
    },
    Sample {
        text: "Script assembled",
        module: "game.js_widget",
        event: "js.assembled.clicked",
        changed: "js.count_changed",
        composed: true,
    },
    Sample {
        text: "Prefab assembled",
        module: "game.js_widget",
        event: "prefab.clicked",
        changed: "js.count_changed",
        composed: true,
    },
];
const C: [Sample; 2] = [
    Sample {
        text: "C custom",
        module: "game.c_widget",
        event: "c.clicked",
        changed: "c.count_changed",
        composed: false,
    },
    Sample {
        text: "C assembled",
        module: "game.c_widget",
        event: "c.assembled.clicked",
        changed: "c.count_changed",
        composed: true,
    },
];

struct CApp(*mut LunaApp);

impl CApp {
    fn new() -> Self {
        let mut app = ptr::null_mut();
        assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
        Self(app)
    }

    fn app(&mut self) -> &mut App {
        // SAFETY: luna_app_create allocated a Box<App> and this test owns its pointer.
        unsafe { &mut *self.0.cast::<App>() }
    }

    fn step(&mut self) {
        assert_eq!(unsafe { luna_platform_step(self.0, 1.0 / 60.0) }, LUNA_OK);
    }

    fn rect(&self, source: u64) -> LunaUiRect {
        let mut rect = LunaUiRect::default();
        assert_eq!(unsafe { luna_ui_rect(self.0, source, &mut rect) }, LUNA_OK);
        rect
    }

    fn observe(&mut self, source: u64, event: &str) {
        assert_eq!(self.rect(source).size, [80.0, 40.0], "{event}");
        let channel = events::UiEvent::NAME;
        let (mut id, mut kind) = (0, 0);
        assert_eq!(
            unsafe { luna_events_channel(self.0, channel.as_ptr().cast(), channel.len(), &mut id) },
            LUNA_OK
        );
        assert_eq!(
            unsafe { luna_symbol_intern(self.0, event.as_ptr().cast(), event.len(), &mut kind) },
            LUNA_OK
        );
        let mut cursor = 0;
        let (mut buf, mut count) = (LunaBuf::default(), 0);
        assert_eq!(
            unsafe { luna_events_read(self.0, id, &mut cursor, &mut buf, &mut count) },
            LUNA_OK
        );
        assert!(count > 0);
        // SAFETY: the nonempty buffer was just allocated by luna_events_read.
        let mut bytes = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) };
        let mut seen = 0;
        for _ in 0..count {
            let header = size_of::<LunaEventHeader>();
            let len = u32::from_ne_bytes(bytes[8..12].try_into().unwrap()) as usize;
            let payload_len = u32::from_ne_bytes(bytes[12..16].try_into().unwrap()) as usize;
            let data = &bytes[header..header + len];
            let event_kind = u32::from_ne_bytes(data[16..20].try_into().unwrap());
            if event_kind == kind {
                assert_eq!(u64::from_ne_bytes(data[24..32].try_into().unwrap()), source);
                assert_eq!(u32::from_ne_bytes(data[20..24].try_into().unwrap()), 5);
                assert_eq!(&bytes[header + len..header + len + payload_len], b"click");
                seen += 1;
            }
            bytes = &bytes[(header + len + payload_len).next_multiple_of(8)..];
        }
        assert_eq!(unsafe { luna_buf_free(&mut buf) }, LUNA_OK);
        assert_eq!(seen, 1, "{event}");
    }
}

impl Drop for CApp {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

#[test]
fn rust_script_and_prefab_widgets_respond_to_mcp_and_are_observable_through_c() {
    let mcp = Mcp::new();
    let mut host = CApp::new();
    let app = host.app();
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("custom-widgets-assets");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(
        path.join("counter.scene"),
        include_str!("fixtures/custom-widgets/counter.scene"),
    )
    .unwrap();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(path.to_str().unwrap()))
        .unwrap();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(luna::PlatformModule).unwrap();
    app.add_module(RustWidgets).unwrap();
    app.add_module(ScriptHost).unwrap();
    app.add_module(luna_agent_link::AgentLink {
        port: mcp.link.local_addr().port(),
    })
    .unwrap();
    set_screen_size(&mut app.registry, [320.0, 160.0], 1.0);
    let scripts = app.registry.find_singleton("luna.script").unwrap();
    app.registry
        .get_mut::<ScriptSettings>(scripts)
        .unwrap()
        .eval = 1;
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/custom-widgets/luna.module");
    let loaded = app
        .invoke("script.load", json!({ "path": source }))
        .unwrap();
    assert_eq!(loaded["enabled"], true);
    let screen = screen_root(&mut app.registry).unwrap();
    app.invoke("custom_js.build", json!({ "parent": screen.to_bits() }))
        .unwrap();
    let template = luna_scene::load_path(&mut app.registry, "counter.scene").unwrap();
    let prefab = luna_scene::instantiate(&mut app.registry, template, Some(screen)).unwrap();
    let child = app.registry.children(prefab).next().unwrap();
    assert_eq!(
        app.registry.get::<UiPart>(child).unwrap().owner,
        Some(prefab)
    );
    host.step();
    mcp.wait_for_engine(&mut || host.step());

    for widget in RUST.into_iter().chain(SCRIPT) {
        let source = mcp.click(&mut || host.step(), widget);
        host.observe(source, widget.event);
        if widget.event == "js.clicked" {
            let app = host.app();
            let id = app.registry.blob_id(luna_ui::draw::DRAW_BLOB).unwrap();
            let e = Entity::from_bits(source).unwrap();
            assert!(app.registry.blob(e, id).is_some_and(|b| !b.is_empty()));
        }
    }
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[path = "support/c_program.rs"]
mod c_program;

#[test]
fn a_c_module_responds_to_real_mcp_clicks_and_reads_the_same_events() {
    let Some(mut program) = c_program::compile("tests/c/ui_custom.c", "luna_c_widget") else {
        return;
    };
    let mcp = Mcp::new();
    let mut process = Process(
        program
            .arg(mcp.link.local_addr().port().to_string())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut poll = || {
        assert!(
            process.0.try_wait().unwrap().is_none(),
            "C widget example exited early"
        )
    };
    mcp.wait_for_engine(&mut poll);
    for sample in C {
        mcp.click(&mut poll, sample);
    }
    process.0.stdin.as_mut().unwrap().write_all(b"\n").unwrap();
    let mut result = None;
    run_until(&mut || {}, "the C widget checks", || {
        result = process.0.try_wait().unwrap();
        result.is_some()
    });
    assert!(result.unwrap().success(), "C widget checks: {result:?}");
}

fn compile_layout_module() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c-layout");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("luna.module"),
        include_str!("fixtures/c-layout/luna.module"),
    )
    .unwrap();
    std::fs::write(dir.join("luna_host.h"), host_header()).unwrap();
    let lib = dir.join(format!(
        "{}c_layout{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let built = Command::new("cc")
        .args([
            "-std=c11", "-Wall", "-Wextra", "-Werror", "-shared", "-fPIC",
        ])
        .arg("-I")
        .arg(dir)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/c/ui_layout.c"))
        .arg("-o")
        .arg(&lib)
        .output()
        .expect("run the C compiler for the layout module");
    assert!(
        built.status.success(),
        "cc failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    lib
}

fn host_header() -> String {
    let abi: Value = serde_json::from_str(luna_abi::ABI_JSON).unwrap();
    let mut header = String::from("#include <stdint.h>\n");
    writeln!(header, "#define LUNA_ABI_VERSION {}", abi["abi"]["major"]).unwrap();
    for status in abi["status"].as_array().unwrap() {
        writeln!(
            header,
            "#define LUNA_{} {}",
            status["name"].as_str().unwrap(),
            status["code"]
        )
        .unwrap();
    }
    header.push_str("typedef struct {\n    uint32_t size;\n");
    for f in abi["functions"].as_array().unwrap() {
        if f["surfaces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "host")
        {
            let result = f["result"].as_str().unwrap();
            let name = f["name"].as_str().unwrap();
            let params = f["params"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["type"].as_str().unwrap())
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(header, "    {result} (*{name})({params});").unwrap();
        }
    }
    header.push_str("} LunaHostV2;\n");
    header
}

#[test]
fn a_c_hot_module_measures_and_arranges_existing_nodes() {
    let lib = compile_layout_module();
    let mut host = CApp::new();
    let app = host.app();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(luna::PlatformModule).unwrap();
    let w = &mut app.registry;
    set_screen_size(w, [320.0, 160.0], 1.0);
    let screen = screen_root(w).unwrap();
    let row = spawn(w, "control", Some(screen)).unwrap();
    let badge = spawn(w, "control", Some(row)).unwrap();
    let sibling = spawn(w, "control", Some(row)).unwrap();
    w.get_mut::<UiPlace>(sibling).unwrap().min_size = [12.0, 0.0];
    let kind = w.intern("game.c_layout.badge").0;
    let arranger = w.intern("game.c_layout.row").0;
    w.get_mut::<UiKind>(badge).unwrap().kind = kind;
    w.insert(row, (UiArranger { arranger },));
    host.step();
    assert_eq!(host.rect(row.to_bits()).size, [0.0, 0.0]);
    assert_eq!(host.rect(sibling.to_bits()).position, [0.0, 0.0]);

    let app = host.app();
    let name = app.load_hot_module(lib).unwrap();
    app.invoke("game.c_layout.register", json!({})).unwrap();
    host.step();
    assert_eq!(host.rect(row.to_bits()).size, [40.0, 7.0]);
    assert_eq!(host.rect(badge.to_bits()).size, [28.0, 7.0]);
    assert_eq!(host.rect(sibling.to_bits()).position, [28.0, 0.0]);
    assert_eq!(host.rect(sibling.to_bits()).size, [12.0, 7.0]);

    host.app().disable_module(&name).unwrap();
    host.step();
    assert_eq!(host.rect(row.to_bits()).size, [0.0, 0.0]);
    assert_eq!(host.rect(badge.to_bits()).size, [0.0, 0.0]);
    assert_eq!(host.rect(sibling.to_bits()).position, [0.0, 0.0]);
    assert_eq!(host.rect(sibling.to_bits()).size, [12.0, 0.0]);
}
