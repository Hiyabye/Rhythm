//! Raising a window on Wayland with an activation token from outside Rhythm
//! (#647). A Wayland compositor brings a window forward only for a token tied
//! to the person's own action. GPUI's `activate_window` asks for one tied to
//! the last press inside Rhythm, which the compositor refuses when the action
//! was elsewhere, such as a click on a notification: GNOME then shows its
//! "is ready" notice instead. The desktop hands such a click's token to the
//! app, and GPUI 0.3 has no way to pass one on, so this module sends
//! `xdg_activation_v1.activate` itself, on GPUI's own Wayland connection.

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::{cell::RefCell, ffi::c_void, ptr::NonNull};
use wayland_client::{
    backend::{Backend, ObjectId},
    globals::{registry_queue_init, GlobalListContents},
    protocol::{wl_registry::WlRegistry, wl_surface::WlSurface},
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

/// The activation global bound on GPUI's connection, kept for the next raise.
struct Activator {
    display: NonNull<c_void>,
    connection: Connection,
    activation: XdgActivationV1,
    /// The queue the global was bound on. It never gets an event, but it must
    /// outlive the proxy assigned to it.
    _queue: EventQueue<State>,
}

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(State: ignore XdgActivationV1);

thread_local! {
    /// GPUI's windows live on the UI thread, and so does this. Leaked, never
    /// dropped: GPUI closes its display before thread-local storage goes
    /// away at exit, and destroying the queue after that crashes.
    static ACTIVATOR: RefCell<Option<&'static Activator>> = const { RefCell::new(None) };
}

/// Sends `token` to activate `window`. Returns `false`, sending nothing, when
/// the window is not a Wayland one (X11 activates without a token) or the
/// compositor offers no `xdg_activation_v1`.
pub(crate) fn activate(window: &gpui_kit::Window, token: String) -> bool {
    let (Ok(display), Ok(surface)) = (
        window.display_handle(),
        HasWindowHandle::window_handle(window),
    ) else {
        return false;
    };
    let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) =
        (display.as_raw(), surface.as_raw())
    else {
        return false;
    };
    ACTIVATOR.with_borrow_mut(|activator| {
        if activator
            .as_ref()
            .is_none_or(|activator| activator.display != display.display)
        {
            *activator = bind(display.display).map(|bound| &*Box::leak(Box::new(bound)));
        }
        let Some(activator) = *activator else {
            return false;
        };
        // SAFETY: GPUI hands out the pointer of a live `wl_surface` proxy on
        // this connection, and the window it belongs to is borrowed for this
        // call, so the surface cannot be destroyed while it runs.
        let id =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) };
        let Ok(surface) = id.and_then(|id| WlSurface::from_id(&activator.connection, id)) else {
            return false;
        };
        activator.activation.activate(token, &surface);
        if let Err(error) = activator.connection.flush() {
            eprintln!("창을 앞으로 가져오지 못했습니다: {error}");
            return false;
        }
        true
    })
}

/// Binds `xdg_activation_v1` on the connection behind `display`, GPUI's.
fn bind(display: NonNull<c_void>) -> Option<Activator> {
    // SAFETY: `display` is the `wl_display` GPUI's Wayland client keeps open
    // for as long as it has windows, and a foreign backend never closes it.
    let backend = unsafe { Backend::from_foreign_display(display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    // One roundtrip on a queue of its own, which leaves GPUI's queue alone.
    let (globals, queue) = registry_queue_init::<State>(&connection)
        .inspect_err(|error| eprintln!("Wayland 전역 객체를 읽지 못했습니다: {error}"))
        .ok()?;
    let activation = globals
        .bind::<XdgActivationV1, _, _>(&queue.handle(), 1..=1, ())
        .ok()?;
    Some(Activator {
        display,
        connection,
        activation,
        _queue: queue,
    })
}
