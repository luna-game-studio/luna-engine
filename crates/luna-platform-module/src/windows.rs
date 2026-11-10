//! Native windows as Registry data: a `NativeWindow` entity asks for an OS window, the platform
//! answers with the open window's `Window` on the same entity.

use std::collections::BTreeMap;

use luna_ecs::{Entity, QueryState, Registry, component};
use luna_platform::WindowRequest;
pub use luna_platform::{
    NATIVE_ALWAYS_ON_TOP, NATIVE_BORDERLESS, NATIVE_NO_FOCUS, NATIVE_POPUP, NATIVE_RESIZABLE,
    NATIVE_TRANSPARENT,
};

use crate::{PLATFORM, ScreenReader, Window};

component! {
    /// Asks `luna.platform` for an OS window besides the main one, open while the entity has
    /// this: `position` from the main window's content top-left corner and `size` in the main
    /// window's logical units, `NATIVE_*` flags, and `present`, the `GpuTexture` the renderer
    /// shows in it. Input from it follows an `INPUT_WINDOW` record naming the entity; once open
    /// the platform writes the window's `Window` on the entity.
    pub struct NativeWindow {
        pub present: Option<Entity>,
        pub position: [f32; 2],
        pub size: [f32; 2],
        pub flags: u32,
    }
}

component! {
    /// Tag on the `luna.platform` singleton while `NativeWindow` entities open OS windows (a
    /// desktop with a window); absent in the browser and headless, where windows stay embedded.
    pub struct NativeWindows {}
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<NativeWindow>();
    registry.register::<NativeWindows>();
}

/// `luna.platform.windows` (`Last`): hands the asked windows to the platform services, which
/// open, move, resize and close OS windows after the frame.
pub(crate) fn request(
    registry: &mut Registry,
    q: &mut QueryState<(Entity, &'static NativeWindow)>,
) {
    let mut asked = BTreeMap::new();
    q.for_each(registry, |(e, w)| {
        let r = WindowRequest {
            position: w.position,
            size: w.size,
            flags: w.flags,
        };
        asked.insert(e.to_bits(), r);
    });
    if let Some(services) = crate::services(registry)
        && services.native_window_requests() != asked
    {
        services.set_native_windows(asked);
    }
}

/// Publishes whether native windows open, and each open one's logical size and scale on its
/// entity (removed once it closed), with its `ScreenReader` once a reader asked for its tree
/// (removed once it closed). Runs in `First`.
pub(crate) fn answer(registry: &mut Registry, q: &mut QueryState<(Entity, &'static NativeWindow)>) {
    let Some(services) = crate::services(registry) else {
        return;
    };
    let platform = registry.singleton(PLATFORM);
    let tagged = registry.get::<NativeWindows>(platform).is_some();
    if services.native_windows() && !tagged {
        registry.insert(platform, (NativeWindows {},));
    } else if !services.native_windows() && tagged {
        registry.remove::<NativeWindows>(platform);
    }
    let mut asked = vec![];
    q.for_each(registry, |(e, _)| asked.push(e));
    let mut answered = vec![];
    registry
        .query::<(Entity, &Window)>()
        .for_each(registry, |(e, _)| answered.push(e));
    for e in answered.into_iter().filter(|&e| e != platform) {
        if !asked.contains(&e) {
            registry.remove::<Window>(e);
        }
    }
    let mut read = vec![];
    registry
        .query::<(Entity, &ScreenReader)>()
        .for_each(registry, |(e, _)| read.push(e));
    for e in read.into_iter().filter(|&e| e != platform) {
        if !asked.contains(&e) {
            registry.remove::<ScreenReader>(e);
        }
    }
    for e in asked {
        let reader = ScreenReader {
            active: services.a11y_active_in(e.to_bits()) as u32,
            requests: services.a11y_requests_in(e.to_bits()),
        };
        if reader.requests > 0 && registry.get::<ScreenReader>(e) != Some(&reader) {
            registry.insert(e, (reader,));
        }
        let window = services
            .native_window_size(e.to_bits())
            .map(|(px, scale)| Window {
                width: px[0] as f32 / scale,
                height: px[1] as f32 / scale,
                scale,
            });
        match window {
            Some(w) if registry.get::<Window>(e) != Some(&w) => {
                registry.insert(e, (w,));
            }
            None if registry.get::<Window>(e).is_some() => {
                registry.remove::<Window>(e);
            }
            _ => {}
        }
    }
}
