//! Accessibility: the UI as an AccessKit tree for screen readers, their actions, and
//! announcements.
//!
//! - **The tree** (`luna.ui.a11y`, end of `PostUpdate`): while a reader is attached
//!   (`luna-platform-module::ScreenReader`), each frame sends the reader, through the platform
//!   services, the nodes that changed since the last frame: the whole tree after each of its
//!   requests, then only nodes whose description differs, found from change logs. A node's id is
//!   its entity's bits; the window is [`WINDOW_NODE`], announcements are [`ANNOUNCER_NODE`].
//!   A native window that may take the system focus has a reader of its own (`ScreenReader` on
//!   its root) and a tree of its own ([`window_tree`]), which the main window's leaves out; one
//!   that never takes it (a popup) is read in its owner's tree.
//! - **Descriptions** come from the node's components ([`roles::WIDGETS`]), overridden by
//!   `UiA11y` (role, live mode) and the `A11Y_*` blobs.
//! - **Actions** arrive as `InputEvent` records and are routed in `luna.ui.route` (`actions`).
//! - **Without a reader** announcements and focus changes go to the platform's live region
//!   (the browser's `aria-live`).

mod actions;
mod data;
pub mod roles;

use std::collections::{BTreeMap, HashMap, HashSet};

use luna_ecs::{ChangeFeed, ChangeLogKey, Entity, Hierarchy, Poll, Registry};
pub use luna_platform::accesskit;
use luna_platform::accesskit::{
    Affine, Live, Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate,
};
use luna_platform::{Services, takes_focus};
use luna_platform_module::{NativeWindow, PLATFORM, ScreenReader};

pub(crate) use actions::route;
pub(crate) use data::ROLE_TABLE;
pub use data::*;
pub use roles::{ROLES, role_name};

use crate::text::TEXT_BLOB;
use crate::*;

/// Blob of a node: the name a reader speaks, instead of its text.
pub const A11Y_NAME: &str = "luna-ui::a11y_name";
/// UTF-8 value presented by the node's screen reader.
pub const A11Y_VALUE: &str = "luna-ui::a11y_value";
/// Blob of a node: its longer description.
pub const A11Y_DESCRIPTION: &str = "luna-ui::a11y_description";
/// Blob of a node: its relations to other nodes, 16-byte records (`REL_*`, entity bits), both
/// little-endian `u64`.
pub const A11Y_RELATIONS: &str = "luna-ui::a11y_relations";
/// Blob of the `luna.ui` singleton: the last announcement; its `UiA11y::live` says how.
pub const ANNOUNCEMENT: &str = "luna-ui::announcement";

/// `UiA11y::live` values: changes are not spoken, spoken when the reader is idle, at once.
pub const LIVE_OFF: u8 = 0;
pub const LIVE_POLITE: u8 = 1;
pub const LIVE_ASSERTIVE: u8 = 2;

/// Relations in `A11Y_RELATIONS`: the node is labelled by, described by, controls, flows to.
pub const REL_LABELLED_BY: u64 = 0;
pub const REL_DESCRIBED_BY: u64 = 1;
pub const REL_CONTROLS: u64 = 2;
pub const REL_FLOW_TO: u64 = 3;

/// The window: the tree's root, holding the UI roots (ids below 2³² are never entities).
pub const WINDOW_NODE: NodeId = NodeId(1);
/// The node that speaks announcements while a reader is attached.
pub const ANNOUNCER_NODE: NodeId = NodeId(2);

/// The accessibility node of UI node `e`.
pub fn node_id(e: Entity) -> NodeId {
    NodeId(e.to_bits())
}

/// The UI node of accessibility node `id`.
pub fn entity_of(id: NodeId) -> Option<Entity> {
    Entity::from_bits(id.0)
}

pub(crate) fn register(registry: &mut Registry) {
    for name in [
        A11Y_NAME,
        A11Y_VALUE,
        A11Y_DESCRIPTION,
        A11Y_RELATIONS,
        ANNOUNCEMENT,
    ] {
        registry.register_blob(name);
    }
}

/// Whether a screen reader is attached (nodes of focus mode accessibility take focus).
pub fn reader_active(registry: &Registry) -> bool {
    let p = registry.find_singleton(PLATFORM);
    p.and_then(|p| registry.get::<ScreenReader>(p))
        .is_some_and(|r| r.active != 0)
}

/// Has `text` spoken: by the reader while one is attached (`assertive` interrupts it), else
/// through the platform's live region. Any module does the same by setting [`ANNOUNCEMENT`] on
/// the `luna.ui` singleton and its `UiA11y::live`.
pub fn announce(registry: &mut Registry, text: &str, assertive: bool) {
    let s = registry.singleton(UI);
    let live = if assertive {
        LIVE_ASSERTIVE
    } else {
        LIVE_POLITE
    };
    registry.insert(
        s,
        (UiA11y {
            live,
            ..UiA11y::default()
        },),
    );
    let blob = registry.register_blob(ANNOUNCEMENT);
    registry.set_blob(s, blob, text.as_bytes().to_vec());
}

/// Sets node `e`'s name for a reader: plain text into [`A11Y_NAME`], clearing its `UiText`
/// name, or a message as that name and `text_args`.
pub fn set_name(registry: &mut Registry, e: Entity, name: impl Into<luna_i18n::Text>) {
    text::bind(registry, e, name.into(), A11Y_NAME, "@name", |t| {
        &mut t.name
    });
}

/// Sets node `e`'s relations (`REL_*`, other node).
pub fn set_relations(registry: &mut Registry, e: Entity, relations: &[(u64, Entity)]) {
    let mut bytes = Vec::with_capacity(relations.len() * 16);
    for &(rel, other) in relations {
        bytes.extend_from_slice(&rel.to_le_bytes());
        bytes.extend_from_slice(&other.to_bits().to_le_bytes());
    }
    let blob = registry.register_blob(A11Y_RELATIONS);
    registry.set_blob(e, blob, bytes);
}

/// The role name a reader is told for node `e` (`ROLES`).
pub fn role_of(registry: &Registry, e: Entity) -> &'static str {
    role_name(describe(registry, e).role())
}

/// What a reader is told about UI node `e`.
pub(crate) fn describe(registry: &Registry, e: Entity) -> Node {
    let mut n = Node::new(Role::GenericContainer);
    let kids = tree::children(registry, e).into_iter();
    let kids = kids.filter(|&c| roles::listed(registry, c));
    n.set_children(kids.map(node_id).collect::<Vec<_>>());
    if registry.get::<UiRoot>(e).is_some() {
        let (size, mut xform) = overlay::root_frame(registry, e);
        // Placed in the pixels of the OS window whose tree holds it.
        let origin = host(registry, e).map_or([0.0; 2], |t| overlay::draw_origin(registry, t));
        xform[4] -= origin[0];
        xform[5] -= origin[1];
        n.set_transform(Affine::new(xform.map(f64::from)));
        n.set_bounds(Rect::new(0.0, 0.0, size[0] as f64, size[1] as f64));
    } else {
        let [a, b, c, d, x, y] = registry.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
        let [w, h] = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
        let corners = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]];
        let p = corners.map(|[u, v]| [a * u + c * v + x, b * u + d * v + y]);
        let lo = |i: usize| p.iter().map(|q| q[i]).fold(f32::MAX, f32::min) as f64;
        let hi = |i: usize| p.iter().map(|q| q[i]).fold(f32::MIN, f32::max) as f64;
        n.set_bounds(Rect::new(lo(0), lo(1), hi(0), hi(1)));
        n.add_action(accesskit::Action::ScrollIntoView);
    }
    let tooltip = input::tooltip_of(registry, e);
    if !tooltip.is_empty() {
        n.set_tooltip(tooltip);
        n.add_action(accesskit::Action::ShowTooltip);
        n.add_action(accesskit::Action::HideTooltip);
    }
    if registry.get::<UiCanvas>(e).is_some_and(|c| c.clip_contents) {
        n.set_clips_children();
    }
    if registry
        .get::<UiMouse>(e)
        .is_some_and(|m| m.filter == MOUSE_PASS)
    {
        n.set_touch_transparent();
    }
    if registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_DISABLED != 0)
    {
        n.set_disabled();
    }
    if input::focus_mode(registry, e) != FOCUS_NONE {
        n.add_action(accesskit::Action::Focus);
        n.add_action(accesskit::Action::Blur);
    }
    for (_, describe) in roles::WIDGETS {
        if describe(registry, e, &mut n) {
            break;
        }
    }
    let a = registry.get::<UiA11y>(e).copied().unwrap_or_default();
    if let Some(role) = data::role(registry, a.role) {
        n.set_role(role);
    }
    data::apply_state(&mut n, a.state);
    data::apply_actions(&mut n, a.actions);
    match a.live {
        LIVE_POLITE => n.set_live(Live::Polite),
        LIVE_ASSERTIVE => n.set_live(Live::Assertive),
        _ => {}
    }
    let bound = text::resolved(registry, e, |r| r.name.clone()).flatten();
    let name = bound.unwrap_or_else(|| roles::blob_text(registry, e, A11Y_NAME));
    if !name.is_empty() {
        n.set_label(name);
    }
    if let Some(value) = registry
        .blob_id(A11Y_VALUE)
        .and_then(|id| registry.blob(e, id))
    {
        n.set_value(String::from_utf8_lossy(value).into_owned());
    }
    let description = roles::blob_text(registry, e, A11Y_DESCRIPTION);
    if !description.is_empty() {
        n.set_description(description);
    }
    let rels = registry
        .blob_id(A11Y_RELATIONS)
        .and_then(|id| registry.blob(e, id));
    for r in rels.unwrap_or_default().as_chunks::<16>().0 {
        let word = |i: usize| u64::from_le_bytes(r[i..i + 8].try_into().unwrap());
        let other = NodeId(word(8));
        match word(0) {
            REL_LABELLED_BY => n.push_labelled_by(other),
            REL_DESCRIBED_BY => n.push_described_by(other),
            REL_CONTROLS => n.push_controlled(other),
            REL_FLOW_TO => n.push_flow_to(other),
            _ => {}
        }
    }
    n
}

/// The native window whose tree holds root `r`'s nodes; none for the main window's. A native
/// window that may take the system focus has a tree of its own; one that never does (a popup)
/// is read in the tree of the window owning it, as an embedded window or the screen is in the
/// main window's.
fn host(registry: &Registry, r: Entity) -> Option<Entity> {
    let mut r = r;
    loop {
        if takes_focus(registry.get::<NativeWindow>(r)?.flags) {
            return Some(r);
        }
        let owner = registry
            .get::<UiWindow>(r)?
            .owner
            .filter(|&o| registry.contains(o))?;
        let next = roles::root_of(registry, owner);
        if next == r {
            return None;
        }
        r = next;
    }
}

/// The UI roots in the main window's tree (`native` none: screen roots by layer, then the
/// shown windows it holds, bottom first) or in native window `native`'s (it and the shown
/// windows it holds).
fn roots(registry: &mut Registry, native: Option<Entity>) -> Vec<Entity> {
    let mut screens: Vec<(i32, Entity)> = all::<UiRoot>(registry)
        .into_iter()
        .filter(|(e, r)| r.kind == ROOT_SCREEN && tree::parent(registry, *e).is_none())
        .filter(|_| native.is_none())
        .map(|(e, r)| (r.layer, e))
        .collect();
    screens.sort_by_key(|&(layer, e)| (layer, e.to_bits()));
    let mut out: Vec<Entity> = screens.into_iter().map(|s| s.1).collect();
    let windows = overlay::stack(registry);
    out.extend(windows.into_iter().filter(|&w| host(registry, w) == native));
    out
}

/// The top node of the main window's tree (`native` none, with the announcer) or of native
/// window `native`'s.
fn window_node(registry: &mut Registry, native: Option<Entity>) -> Node {
    let roots = roots(registry, native);
    let scale = roots
        .first()
        .and_then(|&r| registry.get::<UiRoot>(r))
        .map_or(1.0, |r| if r.scale > 0.0 { r.scale } else { 1.0 }) as f64;
    let mut n = Node::new(Role::Window);
    n.set_transform(Affine::scale(scale));
    let mut kids: Vec<NodeId> = roots.into_iter().map(node_id).collect();
    if native.is_none() {
        kids.push(ANNOUNCER_NODE);
    }
    n.set_children(kids);
    n
}

/// The last announcement and how it is spoken.
fn announcement(registry: &Registry) -> Option<(String, u8)> {
    let s = registry.find_singleton(UI)?;
    let text = roles::blob_text(registry, s, ANNOUNCEMENT);
    let live = registry.get::<UiA11y>(s).map_or(LIVE_POLITE, |a| a.live);
    Some((text, live))
}

fn announcer_node(registry: &Registry) -> Node {
    let mut n = Node::new(Role::Label);
    let (text, live) = announcement(registry).unwrap_or_default();
    n.set_value(text);
    n.set_live(if live == LIVE_ASSERTIVE {
        Live::Assertive
    } else {
        Live::Polite
    });
    n
}

/// The node a reader's focus is on in the main window's tree (`native` none) or native window
/// `native`'s: the keyboard focus owner of the focused window when that tree holds it (the
/// window itself without one), else of native window `native` (itself without one) or of the
/// screen; or the item the owner has current.
fn focus_target(registry: &mut Registry, native: Option<Entity>) -> Option<Entity> {
    let focused = overlay::focused_window(registry).filter(|&w| host(registry, w) == native);
    let owner = match focused.or(native) {
        Some(w) => Some(focus_owner(registry, w).unwrap_or(w)),
        None => roots(registry, None)
            .into_iter()
            .filter(|&r| {
                registry
                    .get::<UiRoot>(r)
                    .is_some_and(|r| r.kind == ROOT_SCREEN)
            })
            .find_map(|r| focus_owner(registry, r)),
    }?;
    Some(roles::focused_item(registry, owner).unwrap_or(owner))
}

/// The UI as a reader sees it: nodes by id, the root and the focused node.
#[derive(Debug, Clone, PartialEq)]
pub struct A11yTree {
    pub root: NodeId,
    pub focus: NodeId,
    pub nodes: BTreeMap<NodeId, Node>,
}

impl Default for A11yTree {
    fn default() -> Self {
        A11yTree {
            root: WINDOW_NODE,
            focus: WINDOW_NODE,
            nodes: BTreeMap::new(),
        }
    }
}

impl A11yTree {
    /// The node of UI node `e`, if the tree holds it.
    pub fn get(&self, e: Entity) -> Option<&Node> {
        self.nodes.get(&node_id(e))
    }

    /// The node of UI node `e`; panics when the tree does not hold it.
    pub fn node(&self, e: Entity) -> &Node {
        self.get(e)
            .unwrap_or_else(|| panic!("entity {} is not in the tree", e.to_bits()))
    }

    /// Applies `update` as a reader does: its nodes replace those with their ids, and nodes no
    /// longer reachable from the root are dropped.
    pub fn apply(&mut self, update: TreeUpdate) {
        if let Some(tree) = update.tree {
            self.root = tree.root;
        }
        self.focus = update.focus;
        self.nodes.extend(update.nodes);
        let mut keep = HashSet::new();
        let mut todo = vec![self.root];
        while let Some(id) = todo.pop() {
            if keep.insert(id)
                && let Some(n) = self.nodes.get(&id)
            {
                todo.extend(n.children());
            }
        }
        self.nodes.retain(|id, _| keep.contains(id));
    }
}

/// Describes `id` and every node below it that `known` lacks, into `out` and `known`.
fn add_subtree(
    registry: &Registry,
    id: NodeId,
    n: Node,
    known: &mut HashMap<NodeId, Node>,
    out: &mut Vec<(NodeId, Node)>,
) {
    let mut todo = vec![(id, n)];
    while let Some((id, n)) = todo.pop() {
        for &c in n.children() {
            if known.contains_key(&c) || todo.iter().any(|t| t.0 == c) {
                continue;
            }
            if let Some(e) = entity_of(c).filter(|&e| registry.contains(e)) {
                todo.push((c, describe(registry, e)));
            }
        }
        known.insert(id, n.clone());
        out.push((id, n));
    }
}

/// The main window's whole tree as a reader would get it now.
pub fn tree(registry: &mut Registry) -> A11yTree {
    data::refresh(registry);
    build(registry, None)
}

/// Native window `w`'s whole tree as its reader would get it now (`w` one that may take the
/// system focus): a window node in its pixels holding its root and the shown windows read in
/// it.
pub fn window_tree(registry: &mut Registry, w: Entity) -> A11yTree {
    data::refresh(registry);
    build(registry, Some(w))
}

fn build(registry: &mut Registry, native: Option<Entity>) -> A11yTree {
    let window = window_node(registry, native);
    let focus = focus_target(registry, native);
    let mut known = HashMap::new();
    let mut out = Vec::new();
    if native.is_none() {
        known.insert(ANNOUNCER_NODE, announcer_node(registry));
        out.push((ANNOUNCER_NODE, announcer_node(registry)));
    }
    add_subtree(registry, WINDOW_NODE, window, &mut known, &mut out);
    let focus = focus.map(node_id).filter(|f| known.contains_key(f));
    A11yTree {
        root: WINDOW_NODE,
        focus: focus.unwrap_or(WINDOW_NODE),
        nodes: out.into_iter().collect(),
    }
}

/// `luna.ui.a11y`'s state (part of the module cache): the main window's reader, each native
/// window's, and the live region's.
pub(crate) struct A11y {
    main: Reader,
    windows: HashMap<Entity, Reader>,
    announcement: ChangeFeed,
    /// The focus last announced through the live region (outer none: nothing yet).
    spoken: Option<Option<Entity>>,
}

/// How many nodes the readers described in the last frame, which `ui.stats` reports.
pub(crate) static DESCRIBED: luna_app::Slot<u64> = luna_app::Slot::new();

/// One reader's copy of its window's tree and where it stopped in the change logs.
struct Reader {
    /// The native window it reads; none for the main window.
    native: Option<Entity>,
    /// The nodes the reader holds, as last sent.
    sent: HashMap<NodeId, Node>,
    /// The request the reader's copy answers; none while it holds no tree.
    request: Option<u32>,
    roles: u64,
    focus: NodeId,
    /// Change logs of what descriptions read, from the reader's last whole tree on.
    watch: ChangeFeed,
    /// Where `LanguageChanged` was read to, once `luna.i18n` registered it: each event (a switch,
    /// or the active language's tables read again) may change the words descriptions build.
    switches: Option<luna_ecs::EventCursor>,
    /// The nodes described since the frame's count was taken.
    described: u64,
}

impl A11y {
    pub(crate) fn new(registry: &mut Registry) -> Self {
        // Followed from now on: an announcement the Registry already holds was made before.
        let mut announcement = ChangeFeed::default();
        announcement.start(registry, |w| {
            vec![ChangeLogKey::Blob(w.register_blob(ANNOUNCEMENT))]
        });
        A11y {
            main: Reader::new(None),
            windows: HashMap::new(),
            announcement,
            spoken: None,
        }
    }

    pub(crate) fn run(&mut self, registry: &mut Registry) {
        data::refresh(registry);
        self.step(registry);
        let windows = self.windows.values_mut();
        let described = std::iter::once(&mut self.main).chain(windows);
        let described = described.map(|r| std::mem::take(&mut r.described)).sum();
        DESCRIBED.put(registry, described);
    }

    fn step(&mut self, registry: &mut Registry) {
        let reader = registry
            .find_singleton(PLATFORM)
            .and_then(|p| registry.get::<ScreenReader>(p))
            .copied();
        let services = luna_platform_module::services(registry);
        let announced = matches!(
            self.announcement
                .poll(registry, |w| vec![ChangeLogKey::Blob(
                    w.register_blob(ANNOUNCEMENT)
                )]),
            Poll::Missed | Poll::Changed(_)
        );
        self.run_windows(registry, services.as_ref());
        let (Some(reader), Some(services)) = (reader.filter(|r| r.active != 0), services) else {
            self.main = Reader::new(None);
            if let Some(s) = luna_platform_module::services(registry) {
                self.speak(registry, &s, announced);
            }
            return;
        };
        self.spoken = None;
        if let Some(update) = self.main.step(registry, reader.requests, announced) {
            services.update_a11y(reader.requests, update);
        }
    }

    /// Sends each native window's reader its window's changes.
    fn run_windows(&mut self, registry: &mut Registry, services: Option<&Services>) {
        let mut read = Vec::new();
        registry
            .query::<(Entity, &NativeWindow, &ScreenReader)>()
            .for_each(registry, |(e, w, r)| {
                if r.active != 0 && takes_focus(w.flags) {
                    read.push((e, r.requests));
                }
            });
        self.windows.retain(|w, _| read.iter().any(|r| r.0 == *w));
        let Some(services) = services else {
            return;
        };
        for (w, requests) in read {
            let reader = self
                .windows
                .entry(w)
                .or_insert_with(|| Reader::new(Some(w)));
            if let Some(update) = reader.step(registry, requests, false) {
                services.update_a11y_in(w.to_bits(), requests, update);
            }
        }
    }

    /// Without a reader: a new announcement, and the role and name of a new focus, go to the
    /// platform's live region.
    fn speak(&mut self, registry: &mut Registry, services: &Services, announced: bool) {
        if announced && let Some((text, live)) = announcement(registry).filter(|a| !a.0.is_empty())
        {
            services.announce(&text, live == LIVE_ASSERTIVE);
        }
        let focus = focus_target(registry, None);
        if self.spoken.is_some_and(|s| s != focus)
            && let Some(f) = focus
        {
            let n = describe(registry, f);
            let role = role_name(n.role()).replace('_', " ");
            let name = n.label().or(n.value()).unwrap_or_default();
            let text = if name.is_empty() {
                role
            } else {
                format!("{name}, {role}")
            };
            services.announce(&text, false);
        }
        self.spoken = Some(focus);
    }
}

impl Reader {
    fn new(native: Option<Entity>) -> Self {
        Reader {
            native,
            sent: HashMap::new(),
            request: None,
            roles: 0,
            focus: WINDOW_NODE,
            watch: ChangeFeed::default(),
            switches: None,
            described: 0,
        }
    }

    /// The update for a reader at request `requests`: the whole tree after a new request, else
    /// what changed (`announced`: the announcement may have).
    fn step(
        &mut self,
        registry: &mut Registry,
        requests: u32,
        announced: bool,
    ) -> Option<TreeUpdate> {
        let switched = match &mut self.switches {
            Some(c) => registry
                .read_events(c)
                .map_or(true, |mut e| e.next().is_some()),
            None => {
                let id = registry.channel_id(luna_i18n::LanguageChanged::NAME);
                self.switches = id.map(|id| registry.channel_cursor(id));
                self.switches.is_some()
            }
        };
        let revision = data::revision(registry);
        let roles_changed = std::mem::replace(&mut self.roles, revision) != revision;
        if self.request != Some(requests) {
            self.request = Some(requests);
            self.watch.start(registry, watch);
            self.whole(registry)
        } else {
            self.changes(registry, announced, switched || roles_changed)
        }
    }

    /// The whole tree, from scratch.
    fn whole(&mut self, registry: &mut Registry) -> Option<TreeUpdate> {
        let t = build(registry, self.native);
        self.described += t.nodes.len() as u64;
        self.sent = t.nodes.clone().into_iter().collect();
        self.focus = t.focus;
        Some(TreeUpdate {
            nodes: t.nodes.into_iter().collect(),
            tree: Some(TreeInfo::new(WINDOW_NODE)),
            tree_id: TreeId::ROOT,
            focus: t.focus,
        })
    }

    /// The nodes whose description changed since the last frame, or none when nothing did.
    /// `describe_all`: a language or role table change may affect any node the reader holds.
    fn changes(
        &mut self,
        registry: &mut Registry,
        announced: bool,
        describe_all: bool,
    ) -> Option<TreeUpdate> {
        let dirty = match self.watch.poll(registry, watch) {
            Poll::Changed(dirty) => dirty,
            Poll::Nothing => Vec::new(),
            Poll::Missed => return self.whole(registry),
        };
        let mut check: Vec<Entity> = Vec::new();
        if describe_all {
            let held = self.sent.keys().filter_map(|&id| entity_of(id));
            check.extend(held.filter(|&e| registry.contains(e)));
        }
        let mut seen: HashSet<Entity> = check.iter().copied().collect();
        // A change can show in the node, its parent's children and its children's state.
        for e in dirty {
            if !registry.contains(e) {
                continue;
            }
            let near = std::iter::once(e)
                .chain(registry.parent(e))
                .chain(registry.children(e));
            for x in near.collect::<Vec<_>>() {
                if seen.insert(x) && self.sent.contains_key(&node_id(x)) {
                    check.push(x);
                }
            }
        }
        check.sort_by_key(|e| e.to_bits());
        let mut changed: Vec<(NodeId, Node)> = Vec::new();
        let window = window_node(registry, self.native);
        if self.sent.get(&WINDOW_NODE) != Some(&window) {
            changed.push((WINDOW_NODE, window));
        }
        if announced && self.native.is_none() {
            let n = announcer_node(registry);
            if self.sent.get(&ANNOUNCER_NODE) != Some(&n) {
                changed.push((ANNOUNCER_NODE, n));
            }
        }
        self.described += check.len() as u64;
        for e in check {
            let n = describe(registry, e);
            if self.sent.get(&node_id(e)) != Some(&n) {
                changed.push((node_id(e), n));
            }
        }
        // Children a node lost leave with their subtrees; a reader drops them too.
        for (id, n) in &changed {
            let old: Vec<NodeId> = self.sent.get(id).map_or(vec![], |o| o.children().to_vec());
            for c in old.into_iter().filter(|c| !n.children().contains(c)) {
                self.forget(c);
            }
        }
        // A changed node still held goes out, with the nodes that joined below it.
        let mut out = Vec::new();
        for (id, n) in changed {
            if self.sent.contains_key(&id) && !out.iter().any(|o: &(NodeId, Node)| o.0 == id) {
                add_subtree(registry, id, n, &mut self.sent, &mut out);
            }
        }
        let focus = focus_target(registry, self.native)
            .map(node_id)
            .filter(|f| self.sent.contains_key(f))
            .unwrap_or(WINDOW_NODE);
        if out.is_empty() && focus == self.focus {
            return None;
        }
        self.focus = focus;
        Some(TreeUpdate {
            nodes: out,
            tree: None,
            tree_id: TreeId::ROOT,
            focus,
        })
    }

    /// Drops node `id` and what it held from the reader's copy.
    fn forget(&mut self, id: NodeId) {
        let mut todo = vec![id];
        while let Some(id) = todo.pop() {
            if let Some(n) = self.sent.remove(&id) {
                todo.extend(n.children());
            }
        }
    }
}

/// The change logs of everything descriptions read.
fn watch(registry: &mut Registry) -> Vec<ChangeLogKey> {
    let mut ids = vec![
        registry.register::<Hierarchy>(),
        registry.register::<UiNode>(),
        registry.register::<UiPart>(),
        registry.register::<UiRoot>(),
        registry.register::<UiCanvas>(),
        registry.register::<UiGlobal>(),
        registry.register::<UiRect>(),
        registry.register::<UiFocus>(),
        registry.register::<UiMouse>(),
        registry.register::<UiA11y>(),
        registry.register::<UiWindowFocus>(),
        // Written again when what a binding shows changed.
        registry.register::<text::UiText>(),
    ];
    for (names, _) in roles::WIDGETS {
        ids.extend(
            names
                .iter()
                .filter_map(|n| registry.component_id_by_name(n)),
        );
    }
    ids.sort();
    ids.dedup();
    let mut keys: Vec<ChangeLogKey> = ids.into_iter().map(ChangeLogKey::Component).collect();
    let blobs = [
        TEXT_BLOB,
        input::TOOLTIP_BLOB,
        A11Y_NAME,
        A11Y_VALUE,
        A11Y_DESCRIPTION,
        A11Y_RELATIONS,
    ];
    for name in blobs.iter().chain(roles::BLOBS) {
        keys.push(ChangeLogKey::Blob(registry.register_blob(name)));
    }
    keys
}
