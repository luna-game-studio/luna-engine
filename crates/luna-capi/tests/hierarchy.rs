use std::ptr;

use luna_capi::*;

struct App(*mut LunaApp);

impl App {
    fn new() -> Self {
        let mut app = ptr::null_mut();
        assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
        App(app)
    }

    fn spawn(&self) -> u64 {
        let mut e = 0;
        let s = unsafe { luna_entity_spawn(self.0, ptr::null(), 0, ptr::null(), 0, &mut e) };
        assert_eq!(s, LUNA_OK);
        e
    }

    fn hierarchy_id(&self) -> u32 {
        let name = "luna-ecs::Hierarchy";
        let mut id = u32::MAX;
        let s = unsafe { luna_component_id(self.0, name.as_ptr().cast(), name.len(), &mut id) };
        assert_eq!(s, LUNA_OK);
        id
    }

    /// `[parent, first_child, last_child, next_sibling, prev_sibling]`, 0 for none.
    fn links(&self, e: u64) -> Result<[u64; 5], LunaStatus> {
        let (mut p, mut len) = (ptr::null(), 0);
        match unsafe { luna_entity_get(self.0, e, self.hierarchy_id(), &mut p, &mut len) } {
            LUNA_OK => {
                assert_eq!(len, 40);
                Ok(unsafe { (p as *const [u64; 5]).read_unaligned() })
            }
            s => Err(s),
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

#[test]
fn c_attaches_detaches_and_despawns_subtrees() {
    let app = App::new();
    let [root, a, b] = [(); 3].map(|_| app.spawn());
    assert_eq!(unsafe { luna_entity_attach(app.0, b, root, 0) }, LUNA_OK);
    assert_eq!(unsafe { luna_entity_attach(app.0, a, root, b) }, LUNA_OK);
    assert_eq!(app.links(root), Ok([0, a, b, 0, 0]));
    assert_eq!(app.links(a), Ok([root, 0, 0, b, 0]));

    assert_eq!(
        unsafe { luna_entity_attach(app.0, root, a, 0) },
        LUNA_ERR_INVALID
    );
    assert_eq!(unsafe { luna_entity_detach(app.0, a) }, LUNA_OK);
    assert_eq!(app.links(root), Ok([0, b, b, 0, 0]));

    assert_eq!(unsafe { luna_entity_despawn(app.0, root) }, LUNA_OK);
    assert_eq!(app.links(b), Err(LUNA_ERR_NOT_FOUND));
    assert_eq!(
        unsafe { luna_entity_attach(app.0, a, root, 0) },
        LUNA_ERR_NOT_FOUND
    );
    assert_eq!(
        unsafe { luna_entity_detach(app.0, root) },
        LUNA_ERR_NOT_FOUND
    );
}

#[test]
fn a_c_query_writing_the_hierarchy_is_a_conflict() {
    let app = App::new();
    let terms = [LunaTerm {
        access: LUNA_ACCESS_WRITE,
        component: app.hierarchy_id(),
    }];
    let desc = LunaQueryDesc {
        terms: terms.as_ptr(),
        term_count: 1,
        with: ptr::null(),
        with_count: 0,
        without: ptr::null(),
        without_count: 0,
        changed: ptr::null(),
        changed_count: 0,
    };
    let mut q = ptr::null_mut();
    assert_eq!(
        unsafe { luna_query_create(app.0, &desc, &mut q) },
        LUNA_ERR_CONFLICT
    );
}
