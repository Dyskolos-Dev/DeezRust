//! What Wayland asks for and winit does not do: bringing a window to the front.
//!
//! On Wayland an application cannot take the focus. It hands the compositor a token that comes
//! from where the user just clicked (the launcher, a notification…), and the compositor raises
//! the window, minimized or not.
use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use iced::window::Window;
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::{self, XdgActivationV1};

/// Whether winit opens its windows on Wayland: it goes by the same variables.
pub fn in_use() -> bool {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET")
}

pub fn is_wayland(window: &dyn Window) -> bool {
    let display = window.display_handle().map(|d| d.as_raw());
    matches!(display, Ok(RawDisplayHandle::Wayland(_)))
}

/// Brings `window` to the front with a `token` from the launcher. Must run on the UI thread.
pub fn activate(window: &dyn Window, token: String) -> Result<(), Box<dyn std::error::Error>> {
    let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) = (
        window.display_handle()?.as_raw(),
        window.window_handle()?.as_raw(),
    ) else {
        return Err("not a Wayland window".into());
    };
    // SAFETY: winit's display outlives its windows, and `window` is alive during this call.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    let (globals, queue) = registry_queue_init::<Ignore>(&connection)?;
    let activation: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ())?;
    // SAFETY: the surface of `window`, alive during this call.
    let id =
        unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) }?;
    let surface = WlSurface::from_id(&connection, id)?;
    activation.activate(token, &surface);
    activation.destroy();
    connection.flush()?;
    Ok(())
}

/// Nothing the compositor answers matters here.
struct Ignore;

impl Dispatch<WlRegistry, GlobalListContents> for Ignore {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgActivationV1, ()> for Ignore {
    fn event(
        _: &mut Self,
        _: &XdgActivationV1,
        _: xdg_activation_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
